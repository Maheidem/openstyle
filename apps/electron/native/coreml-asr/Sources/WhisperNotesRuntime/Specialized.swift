// Whisper Notes · internal evaluation of our pinned step MLProgram with narrower I/O.
import CoreML
import Accelerate
import simd
import Foundation
import CryptoKit

func demand(_ ok: Bool,_ what: String) throws {
    guard ok else {throw ExampleError(what)}
}

final class WNLookup {
    let raw:Data
    init(root:URL)throws{
        raw=try Data(contentsOf:root.appendingPathComponent("NanoDecoderStep.mlmodelc/weights/weight.bin"),options:.alwaysMapped)
        try demand(raw.count==76_200_512,"step weights")
        // SHA-256 pin checked by the lab before starting this process.
    }
    func word(_ id:Int,to array:MLMultiArray){
        raw.withUnsafeBytes{(bytes:UnsafeRawBufferPointer)in
            let src=bytes.baseAddress!.advanced(by:128+id*1024).assumingMemoryBound(to:Int8.self)
            let dst=array.dataPointer.assumingMemoryBound(to:Float16.self)
            let scale=Float16(bitPattern:bytes.load(fromByteOffset:16_793_856+id*2,as:UInt16.self))
            for n in 0..<1024 {dst[n]=Float16(src[n])*scale}
        }
    }
    func phase(_ position:Int,to array:MLMultiArray,context:Int){
        raw.withUnsafeBytes{(bytes:UnsafeRawBufferPointer)in
            let p=bytes.baseAddress!.advanced(by:16_826_688+position*960)
            let out=array.dataPointer
            if context==352 { memcpy(out,p,960) }
            else {
                memcpy(out,p,(128+context-1)*2)
                out.assumingMemoryBound(to:Float16.self)[128+context-1]=0
            }
        }
    }
}
struct Geometry {
    let name:String
    let word:Bool,phase:Bool,half:Bool
    let cross:Int,context:Int
    init(_ name:String,_ a:[Int]){
        self.name=name
        word=a[0] != 0;phase=a[1] != 0;half=a[2] != 0;cross=a[3];context=a[4]
    }
}
func modularStep(_ url:URL,_ shape:Geometry)throws->MLModel{
    let c=MLModelConfiguration()
    c.computeUnits = .cpuAndNeuralEngine
    c.functionName=shape.name
    return try MLModel(contentsOf:url,configuration:c)
}

struct WNCross {
    let values:[String:MLMultiArray]
    init(_ source:[String:MLMultiArray],keep:Int,valid:Int)throws{
        try demand(keep>=valid && valid>0,"incompatible window")
        if keep==438 {values=source;return}
        let x=try zeros([4,8,128,keep],.float16),y=try zeros([4,8,keep,128],.float16),z=try zeros([1,keep],.float16)
        guard let k=source["cross_keys"],let v=source["cross_values"]else{throw ExampleError("no cross")}
        let ks=k.strides.map(\.intValue),vs=v.strides.map(\.intValue)
        try demand(ks[3]==1 && vs[3]==1,"cross stride")
        withExtendedLifetime((x,y,z,k,v)){
            let xi=k.dataPointer.assumingMemoryBound(to:Float16.self)
            let yi=v.dataPointer.assumingMemoryBound(to:Float16.self)
            let xo=x.dataPointer.assumingMemoryBound(to:Float16.self)
            let yo=y.dataPointer.assumingMemoryBound(to:Float16.self)
            for head in 0..<32 {
                let sk=xi+(head/8)*ks[0]+(head%8)*ks[1]
                let sv=yi+(head/8)*vs[0]+(head%8)*vs[1]
                let d=yo+head*128*keep
                for row in 0..<128 {memcpy(xo+(head*128+row)*keep,sk+row*ks[2],valid*2)}
                if vs[2]==128 {memcpy(d,sv,valid*256)}
                else {for row in 0..<valid {memcpy(d+row*128,sv+row*vs[2],256)}}
            }
            z.dataPointer.assumingMemoryBound(to:Float16.self).advanced(by:valid).update(repeating:-10000,count:keep-valid)
        }
        values=["cross_keys":x,"cross_values":y,"cross_bias":z]
    }
}

func screenedWinner(_ scores:MLMultiArray,fast:Bool,half:Bool)throws->Int{
    if !fast && !half {return try argmax(scores)}
    let pitch=scores.strides[1].intValue
    return try withExtendedLifetime(scores) {
        if half {
            let p=scores.dataPointer.assumingMemoryBound(to:Float16.self)
            var best=0
            for i in 0..<16384 {
                guard p[i*pitch].isFinite else {throw ExampleError("invalid logits")}
                if p[i*pitch]>p[best*pitch]{best=i}
            }
            return best
        }
        let p=scores.dataPointer.assumingMemoryBound(to:Float.self)
        guard pitch==1 else { return try argmax(scores) }
        var largest:Float=0,n:vDSP_Length=0
        // A NaN check is explicit. vDSP extremum semantics alone do not guarantee it.
        let raw=UnsafeRawPointer(p)
        var v=SIMD8<UInt32>.zero
        for i in 0..<2048 {
            let w=raw.loadUnaligned(fromByteOffset:i*32,as:SIMD8<UInt32>.self) & 0x7f80_0000
            v.replace(with:w,where:w .> v)
        }
        try demand(v.max()<0x7f80_0000,"invalid logit exponent")
        vDSP_maxvi(p,1,&largest,&n,16384)
        try demand(n<16384 && p[Int(n)]==largest,"index or pitch")
        for i in 0..<Int(n) where p[i] == largest { return i }
        return Int(n)
    }
}
final class StepWindow {
    let model:MLModel,geometry:Geometry,lookup:WNLookup
    let keys:MLMultiArray,vals:MLMultiArray,token:MLMultiArray,position:MLMultiArray
    let inputs:[String:MLMultiArray],features:MLFeatureProvider
    let opts:MLPredictionOptions
    let style:Int
    init(_ model:MLModel,_ g:Geometry,table:WNLookup,cross:[String:MLMultiArray],valid:Int,style:Int)throws{
        self.model=model;geometry=g;lookup=table;self.style=style
        keys=try (style&8==0 ? zeros([4,4,g.context-1,128],.float16):surface([4,4,g.context-1,128]))
        vals=try (style&8==0 ? zeros([4,4,g.context-1,128],.float16):surface([4,4,g.context-1,128]))
        token=try zeros(g.word ? [1,1024]:[1],g.word ? .float16:.int32)
        position=try zeros(g.phase ? [1,128+g.context]:[1],g.phase ? .float16:.int32)
        var d=try WNCross(cross,keep:g.cross,valid:valid).values
        if style&32 != 0 {
            for name in ["cross_keys","cross_values"] {d[name]=try surfaceCopy(d[name]!)}
        }
        d["self_keys"]=keys;d["self_values"]=vals
        d[g.word ? "embedding":"token"]=token;d[g.phase ? "phase_mask":"position"]=position
        inputs=d
        if style&128 != 0 {features=StaticFeatures(d)}
        else {features=try MLDictionaryFeatureProvider(dictionary:d.mapValues{MLFeatureValue(multiArray:$0)})}
        opts=MLPredictionOptions()
        if style&16 != 0 {
            opts.outputBackings=["new_keys":try surface([4,4,1,128]),"new_values":try surface([4,4,1,128])]
        } else if style&2 != 0 {
            opts.outputBackings=["new_keys":try zeros([4,4,1,128],.float16),"new_values":try zeros([4,4,1,128],.float16),"logits":try zeros([1,16384],g.half ? .float16:.float32)]
        }
    }
    func update(_ data:MLMultiArray,_ dst:MLMultiArray,_ p:Int,_ n:Int)throws{
        if p==geometry.context-1{return}
        try demand(p>=0 && p+n<geometry.context,"cache size")
        if style&88 != 0 {try storeKV(data,dst,p,n,bulk:style&64 != 0);return}
        let s=data.strides.map(\.intValue),stride=(geometry.context-1)*128
        try withExtendedLifetime((data,dst)) {
            let a=data.dataPointer.assumingMemoryBound(to:Float16.self),b=dst.dataPointer.assumingMemoryBound(to:Float16.self)
            for head in 0..<16 {
                let r=a+(head/4)*s[0]+(head%4)*s[1]
                let d=b+head*stride+p*128
                for j in 0..<n {
                    let v=r+j*s[2]
                    for c in 0..<128 {
                        let w=v[c*s[3]]
                        guard w.isFinite else {throw ExampleError("bad cache")}
                        d[j*128+c]=w
                    }
                }
            }
        }
    }
    func accept(_ out:MLFeatureProvider,_ p:Int)throws->Int{
        let n=p==0 ? 6:1, half=p>0 && geometry.half
        try update(output(out,"new_keys",[4,4,n,128]),keys,p,n)
        try update(output(out,"new_values",[4,4,n,128]),vals,p,n)
        let top=try output(out,"logits",[1,16384],type:half ? .float16:.float32)
        return try screenedWinner(top,fast:style&4 != 0,half:half)
    }
    func advance(_ id:Int,_ p:Int)throws->Int{
        try demand((0..<16384).contains(id) && (6..<geometry.context).contains(p),"out of bounds")
        if geometry.word {lookup.word(id,to:token)}
        else {token.dataPointer.storeBytes(of:Int32(id),as:Int32.self)}
        if geometry.phase {lookup.phase(p,to:position,context:geometry.context)}
        else {position.dataPointer.storeBytes(of:Int32(p),as:Int32.self)}
        let result:MLFeatureProvider
        if style&1 != 0 {result=try model.prediction(from:features,options:opts)}
        else {result=try predict(model,inputs)}
        return try accept(result,p)
    }
}
