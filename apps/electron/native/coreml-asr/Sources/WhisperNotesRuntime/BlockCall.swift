import CoreML
import Foundation
import Accelerate

/// Fixed block. Each lane may attend to the real prefix and the lanes up to itself.
/// The caller commits only the causal prefix through the first disagreement.
final class BlockCall {
    let g:Geometry,model:MLModel,n:Int,history:Int
    let features:MLDictionaryFeatureProvider
    let embedding:MLMultiArray,phase:MLMultiArray,attention:MLMultiArray,keys:MLMultiArray,values:MLMultiArray
    let table:WNLookup
    let opts=MLPredictionOptions()
    let cross:WNCross
    var lowest=Float.greatestFiniteMagnitude
    private var rootPosition=0
    init(_ shape:Geometry,_ block:MLModel,width:Int,table:WNLookup,cross:[String:MLMultiArray],valid:Int)throws {
        g=shape;model=block;n=width;history=shape.context-1
        self.table=table
        self.cross=try WNCross(cross,keep:g.cross,valid:valid)
        embedding=try zeros([width,1024],.float16)
        phase=try zeros([width,128],.float16)
        attention=try zeros([1,2*width,history+width],.float16)
        keys=try zeros([4,4,history,128],.float16)
        values=try zeros([4,4,history,128],.float16)
        var x=self.cross.values
        x["embedding"]=embedding;x["phase"]=phase;x["validity"]=attention;x["self_keys"]=keys;x["self_values"]=values
        features=try MLDictionaryFeatureProvider(dictionary:x.mapValues{MLFeatureValue(multiArray:$0)})
        try demand(width>0 && width<=32 && history>=6+width,"invalid geometry")
        let p=attention.dataPointer.assumingMemoryBound(to:Float16.self)
        for h in 0..<2*width {
            let base=p+h*(history+width)
            base.update(repeating:-10000,count:history)
            let start=h%width+1
            (base+history+start).update(repeating:-10000,count:width-start)
        }
    }
    func consume(_ out:MLFeatureProvider,_ at:Int,_ count:Int)throws{
        let width=at==0 ? 6:n
        try demand(at>=0 && at+count<=history+1 && count>=1 && count<=width,"unsafe commit")
        for (name,buf) in [("new_keys",keys),("new_values",values)] {
            let z=try output(out,name,[4,4,width,128])
            let s=z.strides.map(\.intValue)
            try withExtendedLifetime((z,buf)) {
                let a=z.dataPointer.assumingMemoryBound(to:Float16.self),b=buf.dataPointer.assumingMemoryBound(to:Float16.self)
                for h in 0..<16 {
                    let row=a+(h/4)*s[0]+(h%4)*s[1]
                    for j in 0..<min(count,history-at){
                        let src=row+j*s[2],dst=b+(h*history+at+j)*128
                        for c in 0..<128 {
                            let v=src[c*s[3]]
                            guard v.isFinite else{throw ExampleError("bad K/V")}
                            dst[c]=v
                        }
                    }
                }
            }
        }
    }
    func load(_ out:MLFeatureProvider)throws->Int{
        try consume(out,0,6)
        return try argmax(output(out,"logits",[1,16384],type:.float32))
    }
    func reset(){rootPosition=0}
    func generate(_ ids:[Int],at p:Int)throws->(taken:Int,next:Int) {
        try demand((1...n).contains(ids.count) && p>=6 && p+ids.count<=g.context && p<=history,"unsafe query")
        try table.pack(ids:ids,at:p,lanes:n,word:embedding,phase:phase)
        withExtendedLifetime(attention){
            let a=attention.dataPointer.assumingMemoryBound(to:Float16.self)
            for t in 0..<2*n {
                let row=a+t*(history+n)
                if rootPosition>p{(row+p).update(repeating:-10000,count:rootPosition-p)}
                (row+min(rootPosition,p)).update(repeating:0,count:max(0,p-rootPosition))
            }
        }
        rootPosition=p
        let out=try model.prediction(from:features,options:opts)
        let scores=try output(out,"logits",[n,16384],type:.float32)
        let stride=scores.strides.map(\.intValue)
        let (accepted,bonus)=try withExtendedLifetime(scores){()throws->(Int,Int) in
            let p=scores.dataPointer.assumingMemoryBound(to:Float.self)
            for i in ids.indices {
                let row=p+i*stride[0]
                let (best,gap)=try bestAndGap(row,stride[1])
                lowest=min(lowest,gap)
                if i==ids.count-1 || best != ids[i+1] || best==3 {return(i+1,best)}
            }
            throw ExampleError("zero draft")
        }
        try consume(out,p,accepted)
        return (accepted,bonus)
    }
}
extension WNLookup {
    func pack(ids:[Int],at pos:Int,lanes:Int,word:MLMultiArray,phase:MLMultiArray)throws {
        try demand(ids.allSatisfy{(0..<16384).contains($0)} && pos>=0 && pos+ids.count<=352,"ids or position")
        raw.withUnsafeBytes{(bytes:UnsafeRawBufferPointer)in
            let ptr=bytes.baseAddress!
            let out=word.dataPointer.assumingMemoryBound(to:Float16.self)
            let rot=phase.dataPointer
            for lane in 0..<lanes {
                let token=lane<ids.count ? ids[lane]:3
                let loc=min(351,pos+lane)
                let source=ptr.advanced(by:128+token*1024).assumingMemoryBound(to:Int8.self)
                let scale=Float16(bitPattern:bytes.load(fromByteOffset:16_793_856+token*2,as:UInt16.self))
                let dst=out+lane*1024
                for n in 0..<1024{dst[n]=Float16(source[n])*scale}
                memcpy(rot.advanced(by:lane*256),ptr.advanced(by:16_826_688+loc*960),256)
            }
        }
    }
}
