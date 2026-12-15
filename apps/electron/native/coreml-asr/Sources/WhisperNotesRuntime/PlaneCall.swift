// Copyright 2026 Whisper Notes, Apache-2.0. Swift implementation under test.
// One independent recording window per lane. These are not beams. No mutable
// state can be shared across calls to a recognizer or unrelated recordings.
import Foundation
import CoreML
import simd
import Accelerate

struct LaneShape {
    let lanes,frames,context:Int
    let persistent:Bool
    let vectorized:Bool
    init(_ n:Int,_ frames:Int=438,_ context:Int=352,_ cached:Bool=false,fast:Bool=true)throws{
        try demand([2,3,4,6,8,12,16].contains(n) && [438,448].contains(frames) && [160,192,224,352].contains(context),"batch geometry")
        lanes=n;self.frames=frames;self.context=context;persistent=cached;vectorized=fast
    }
}

final class LaneCall {
    let width:Int,step:MLModel,table:WNLookup
    let shape:LaneShape
    let features:MLDictionaryFeatureProvider
    let embed,phase,mask,keys,values,crossMask:MLMultiArray
    let crossK,crossV:MLMultiArray?
    let state:MLState?
    let options=MLPredictionOptions()
    init(shape spec:LaneShape,model:MLModel,lookup:WNLookup)throws{
        let n=spec.lanes,f=spec.frames,t=spec.context
        shape=spec;width=n;step=model;table=lookup
        embed=try zeros([n,1024],.float16)
        phase=try zeros([n*4,1,128],.float16)
        mask=try zeros([n*4,1,t],.float16)
        keys=try zeros([4,n*4,t-1,128],.float16)
        values=try zeros([4,n*4,t-1,128],.float16)
        crossMask=try zeros([n*8,1,f],.float16)
        var inputs=["embedding":embed,"phase":phase,"validity":mask,"self_keys":keys,"self_values":values,"cross_bias":crossMask]
        let dimK=[4,n*8,128,f],dimV=[4,n*8,f,128]
        if spec.persistent {
            let s=model.makeState()
            let shapes=["cross_keys_state":dimK,"cross_values_state":dimV]
            let targets=model.modelDescription.stateDescriptionsByName
            try demand(Set(targets.keys)==Set(shapes.keys),"state metadata")
            for (name,dims) in shapes {
                try s.withMultiArray(for:name) { arr in
                    try demand(arr.dataType == .float16 && arr.shape.map(\.intValue)==dims,"unexpected ML state shape")
                    arr.withUnsafeMutableBytes{b,_ in memset(b.baseAddress!,0,b.count);return ()}
                }
            }
            state=s;crossV=nil;crossK=nil
        }else{
            state=nil
            crossK=try zeros(dimK,.float16);crossV=try zeros(dimV,.float16)
            inputs["cross_keys"]=crossK;inputs["cross_values"]=crossV
        }
        features=try MLDictionaryFeatureProvider(dictionary:inputs.mapValues{MLFeatureValue(multiArray:$0)})
    }
    func begin(_ lane:Int,_ ctx:[String:MLMultiArray],_ prefill:MLFeatureProvider)throws->Int{
        try demand((0..<width).contains(lane),"invalid lane")
        let f=shape.frames,t=shape.context
        for (name,dst,rows,cols) in [("cross_keys",crossK,128,438),("cross_values",crossV,438,128)] {
            guard let src=ctx[name]else{throw ExampleError("missing cross attention")}
            try demand(src.dataType == .float16 && src.shape.map(\.intValue)==[4,8,rows,cols],"cross attention shape")
            func update(_ target:MLMultiArray)throws {
                let rr=rows==438 ? f:rows,cc=cols==438 ? f:cols
                try demand(target.shape.map(\.intValue)==[4,width*8,rr,cc],"cross shape")
                try src.withUnsafeBytes{source in
                    let s=src.strides.map(\.intValue)
                    try target.withUnsafeMutableBytes{dest,d in
                        try demand(d.count==4 && s[3]==1 && d[3]==1 && s.allSatisfy{$0>0} && d.allSatisfy{$0>0},"cross pitch")
                        let hiIn=3*s[0]+7*s[1]+(rows-1)*s[2]+cols
                        let hiOut=3*d[0]+(lane*8+7)*d[1]+(rr-1)*d[2]+cc
                        try demand(hiIn<=source.count/2 && hiOut<=dest.count/2,"cross extent")
                        let a=source.baseAddress!.assumingMemoryBound(to:Float16.self)
                        let b=dest.baseAddress!.assumingMemoryBound(to:Float16.self)
                        for l in 0..<4 {for h in 0..<8 {
                            let x=a+l*s[0]+h*s[1],y=b+l*d[0]+(lane*8+h)*d[1]
                            if s[2]==cols && d[2]==cols {memcpy(y,x,2*rows*cols)}
                            else {for j in 0..<rows {memcpy(y+j*d[2],x+j*s[2],cols*2)}}
                        }}
                    }
                }
            }
            if let state {try state.withMultiArray(for:name+"_state",update)}
            else if let dst{try update(dst)}else{throw ExampleError("missing storage")}
        }
        guard let bias=ctx["cross_bias"],bias.shape.map(\.intValue)==[1,438],bias.dataType == .float16,bias.strides[1].intValue==1 else{throw ExampleError("cross mask")}
        withExtendedLifetime((bias,crossMask)) {
            for h in 0..<8 {
                let b=crossMask.dataPointer.assumingMemoryBound(to:Float16.self)+(lane*8+h)*f
                memcpy(b,bias.dataPointer,876)
                if f>438 {(b+438).update(repeating:-10000,count:f-438)}
            }
        }
        for array in [keys,values] {
            for i in 0..<4 {memset(array.dataPointer.advanced(by:(i*width+lane)*4*(t-1)*256),0,4*(t-1)*256)}
        }
        return try consume(prefill,lane:lane,position:0)
    }
    func consume(_ result:MLFeatureProvider,lane:Int,position:Int)throws->Int{
        let count=position==0 ? 6:1
        let lanes=position==0 ? 1:width
        let caller=position==0 ? 0:lane,capacity=shape.context-1
        for (name,dst) in [("new_keys",keys),("new_values",values)]{
            let src=try output(result,name,[4,lanes*4,count,128])
            let s=src.strides.map(\.intValue)
            try demand(s.allSatisfy{$0>0},"invalid stride")
            try withExtendedLifetime((src,dst)) {
                let a=src.dataPointer.assumingMemoryBound(to:Float16.self)
                let b=dst.dataPointer.assumingMemoryBound(to:Float16.self)
                for l in 0..<4 {for j in 0..<4 {
                    let from=a+l*s[0]+(caller*4+j)*s[1]
                    for k in 0..<count {
                        let v=from+k*s[2]
                        if shape.vectorized && s[3]==1 {
                            var invalid=SIMD8<UInt16>.zero
                            let r=UnsafeRawPointer(v)
                            for offset in 0..<16 {
                                let bits=r.loadUnaligned(fromByteOffset:offset*16,as:SIMD8<UInt16>.self)
                                let e=bits & 0x7c00
                                invalid.replace(with:e,where:e .> invalid)
                            }
                            guard invalid.max()<0x7c00 else{throw ExampleError("nonfinite cache")}
                            if position+k<capacity {
                                let to=b+(((l*width+lane)*4+j)*capacity+position+k)*128
                                memcpy(to,v,256)
                            }
                        }else{
                            for c in 0..<128 {
                                let x=v[c*s[3]]
                                guard x.isFinite else{throw ExampleError("nonfinite cache")}
                                if position+k<capacity {b[(((l*width+lane)*4+j)*capacity+position+k)*128+c]=x}
                            }
                        }
                    }
                }}
            }
        }
        let scores=try output(result,"logits",[lanes,16384],type:.float32)
        return try withExtendedLifetime(scores){
            let p=scores.dataPointer.assumingMemoryBound(to:Float.self)+caller*scores.strides[0].intValue
            let stride=scores.strides[1].intValue
            if shape.vectorized && stride==1 {
                let raw=UnsafeRawPointer(p)
                var peak=SIMD4<Float>(repeating:-.infinity),magnitude=SIMD4<UInt32>.zero
                for i in 0..<4096 {
                    let v=raw.loadUnaligned(fromByteOffset:i*16,as:SIMD4<Float>.self)
                    peak=simd_max(peak,v)
                    magnitude=simd_max(magnitude,unsafeBitCast(v,to:SIMD4<UInt32>.self) & 0x7fff_ffff)
                }
                guard magnitude.max()>0 && magnitude.max()<0x7f80_0000 else{throw ExampleError("invalid scores")}
                let top=peak.max()
                for i in 0..<4096 {
                    let v=raw.loadUnaligned(fromByteOffset:i*16,as:SIMD4<Float>.self)
                    if any(v .== top){for j in 0..<4 where v[j]==top{return i*4+j}}
                }
                throw ExampleError("score index")
            }
            var best=0,nonzero=false
            for j in 0..<16384 {
                let score=p[j*stride]
                guard score.isFinite else{throw ExampleError("invalid logit")}
                if score != 0{nonzero=true}
                if score>p[best*stride]{best=j}
            }
            guard nonzero else{throw ExampleError("zero scores")}
            return best
        }
    }
    func run(_ tokens:[Int],_ positions:[Int])throws->[Int]{
        try Task.checkCancellation()
        var next=tokens
        let t=shape.context
        try demand(tokens.count==width && positions.count==width,"invalid input count")
        try table.raw.withUnsafeBytes{(data:UnsafeRawBufferPointer)in
            for i in 0..<width {
                if tokens[i]==3 {continue}
                let x=tokens[i],pos=positions[i]
                try demand((0..<16384).contains(x) && (6..<t).contains(pos),"invalid step")
                let p=data.baseAddress!.advanced(by:128+x*1024).assumingMemoryBound(to:Int8.self)
                let dst=embed.dataPointer.assumingMemoryBound(to:Float16.self)+i*1024
                let scale=Float16(bitPattern:data.load(fromByteOffset:16_793_856+x*2,as:UInt16.self))
                for k in 0..<1024 {dst[k]=Float16(p[k])*scale}
                let row=data.baseAddress!.advanced(by:16_826_688+pos*960)
                for h in 0..<4 {
                    memcpy(phase.dataPointer.advanced(by:(i*4+h)*256),row,256)
                    let b=mask.dataPointer.assumingMemoryBound(to:Float16.self)+(i*4+h)*t
                    memcpy(b,row.advanced(by:256),(t-1)*2)
                    b[t-1]=0
                }
            }
        }
        let out:MLFeatureProvider
        if let state {out=try step.prediction(from:features,using:state,options:options)}
        else {out=try step.prediction(from:features,options:options)}
        for i in 0..<width where tokens[i] != 3 {
            next[i]=try consume(out,lane:i,position:positions[i])
        }
        return next
    }
}
