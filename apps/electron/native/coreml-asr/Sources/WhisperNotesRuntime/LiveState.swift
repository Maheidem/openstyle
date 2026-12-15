// Swift host for isolated on-device state tests. One fresh context per request.
import Foundation
import CoreML
func seedState(_ state:MLState,_ key:String,_ source:MLMultiArray)throws {
    try state.withMultiArray(for:key+"_state"){target in
        let shape=source.shape.map(\.intValue)
        let extent=target.shape.map(\.intValue)
        try demand(extent.count==4 && shape.count==4 && source.dataType == .float16 && target.dataType == .float16,"state data")
        try demand(shape[0]==extent[0] && shape[1]==extent[1] && shape[3]==extent[3] && shape[2]<=extent[2],"state layout")
        try source.withUnsafeBytes{input in
            let s=source.strides.map(\.intValue)
            try target.withUnsafeMutableBytes{out,d in
                try demand(s[3]==1 && d[3]==1,"state stride")
                if shape[2]<extent[2]{memset(out.baseAddress!,0,out.count)}
                for l in 0..<shape[0] {
                    for h in 0..<shape[1] {
                        let a=l*s[0]+h*s[1],b=l*d[0]+h*d[1]
                        let cols=shape[3],rows=shape[2]
                        try demand((a+(rows-1)*s[2]+cols)*2<=input.count && (b+(rows-1)*d[2]+cols)*2<=out.count,"buffer too small")
                        if s[2]==cols && d[2]==cols {
                            memcpy(out.baseAddress!.advanced(by:b*2),input.baseAddress!.advanced(by:a*2),2*rows*cols)
                        }else{
                            for i in 0..<rows {
                                memcpy(out.baseAddress!.advanced(by:(b+i*d[2])*2),input.baseAddress!.advanced(by:(a+i*s[2])*2),cols*2)
                            }
                        }
                    }
                }
            }
        }
    }
}
final class Persist {
    let model:MLModel,shape:Geometry,state:MLState,lookup:WNLookup
    let slot:MLMultiArray?,embedding:MLMultiArray,phase:MLMultiArray
    let keys:MLMultiArray?,vals:MLMultiArray?
    let features:MLDictionaryFeatureProvider
    let options=MLPredictionOptions()
    var previous:Int = -1
    init(_ model:MLModel,_ g:Geometry,table:WNLookup,cross:[String:MLMultiArray],valid:Int)throws {
        self.model=model;shape=g;lookup=table
        let keepAll=g.name.hasPrefix("all")
        state=model.makeState()
        var inputs=try WNCross(cross,keep:g.cross,valid:valid).values
        for name in ["cross_keys","cross_values"] {
            try seedState(state,name,inputs.removeValue(forKey:name)!)
        }
        if keepAll {
            keys=nil;vals=nil
            let a=try zeros([1,1,g.context-1,1],.float16)
            slot=a;inputs["slot"]=a
        }else {
            slot=nil
            let k=try zeros([4,4,g.context-1,128],.float16)
            let v=try zeros([4,4,g.context-1,128],.float16)
            inputs["self_keys"]=k;inputs["self_values"]=v;keys=k;vals=v
        }
        embedding=try zeros([1,1024],.float16)
        phase=try zeros([1,128+g.context],.float16)
        inputs["phase_mask"]=phase;inputs["embedding"]=embedding
        features=try MLDictionaryFeatureProvider(dictionary:inputs.mapValues{ MLFeatureValue(multiArray:$0) })
    }
    func accept(_ out:MLFeatureProvider,_ p:Int)throws->Int{
        let n=p==0 ? 6:1
        if slot==nil || p==0 {
            for (label,target) in [("keys",keys),("values",vals)] {
                let src=try output(out,"new_"+label,[4,4,n,128])
                if let dst=target {
                    if p<shape.context-1 {
                        let stride=src.strides.map(\.intValue)
                        try withExtendedLifetime(src) {
                            let a=src.dataPointer.assumingMemoryBound(to:Float16.self)
                            let b=dst.dataPointer.assumingMemoryBound(to:Float16.self)
                            for h in 0..<16 {
                                let x=a+(h/4)*stride[0]+(h%4)*stride[1]
                                let y=b+(h*(shape.context-1)+p)*128
                                for t in 0..<n {
                                    for c in 0..<128 {
                                        let q=x[t*stride[2]+c*stride[3]]
                                        guard q.isFinite else{throw ExampleError("invalid self cache")}
                                        y[t*128+c]=q
                                    }
                                }
                            }
                        }
                    }
                }else{try seedState(state,"self_"+label,src)}
            }
        }
        return try argmax(output(out,"logits",[1,16384],type:.float32))
    }
    func advance(_ id:Int,_ p:Int)throws->Int {
        try demand((0..<16384).contains(id) && (6..<shape.context).contains(p) && (previous == -1 ? p==6:p==previous+1),"invalid token or position")
        lookup.word(id,to:embedding)
        lookup.phase(p,to:phase,context:shape.context)
        if let slot=slot {
            let v=slot.dataPointer.assumingMemoryBound(to:Float16.self)
            if previous >= 0 {v[previous]=0}
            if p<shape.context-1 {v[p]=1}
        }
        previous=p
        return try accept(model.prediction(from:features,using:state,options:options),p)
    }
}
