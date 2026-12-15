// Whisper Notes · offline engineering probe
import Accelerate
import CoreML
import CoreVideo
import Foundation

final class StaticFeatures:NSObject,MLFeatureProvider {
    let dict:[String:MLFeatureValue]
    let featureNames:Set<String>
    init(_ inputs:[String:MLMultiArray]) {
        dict=inputs.mapValues{MLFeatureValue(multiArray:$0)}
        featureNames=Set(inputs.keys)
        super.init()
    }
    func featureValue(for featureName:String)->MLFeatureValue? {dict[featureName]}
}
func surface(_ dims:[Int])throws->MLMultiArray {
    guard let width=dims.last,width>0 else {throw ExampleError("dimensions")}
    let height=dims.dropLast().reduce(1,*)
    let options=[kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]] as CFDictionary
    var raw:CVPixelBuffer?
    let status=CVPixelBufferCreate(kCFAllocatorDefault,width,height,kCVPixelFormatType_OneComponent16Half,options,&raw)
    guard status==kCVReturnSuccess,let pb=raw,CVPixelBufferLockBaseAddress(pb,[])==kCVReturnSuccess else {throw ExampleError("surface create or lock "+String(status))}
    guard let p=CVPixelBufferGetBaseAddress(pb),CVPixelBufferGetBytesPerRow(pb)>=width*2 else {
        CVPixelBufferUnlockBaseAddress(pb,[])
        throw ExampleError("surface base")
    }
    memset(p,0,height*CVPixelBufferGetBytesPerRow(pb))
    try demand(CVPixelBufferUnlockBaseAddress(pb,[])==kCVReturnSuccess,"surface unlock")
    let x=MLMultiArray(pixelBuffer:pb,shape:dims.map{NSNumber(value:$0)})
    try demand(x.dataType == .float16 && x.strides.last?.intValue==1,"surface shape")
    return x
}
func storeKV(_ src:MLMultiArray,_ dst:MLMultiArray,_ at:Int,_ n:Int,bulk:Bool)throws{
    try demand(at>=0 && n>0 && at+n<=dst.shape[2].intValue,"KV bounds")
    try src.withUnsafeBytes{a in
        let s=src.strides.map(\.intValue)
        try dst.withUnsafeMutableBytes{b,d in
            try demand(s.count==4 && d.count==4 && s.allSatisfy{$0>0} && d.allSatisfy{$0>0},"strides")
            let hiSrc=3*s[0]+3*s[1]+(n-1)*s[2]+127*s[3]
            let hiDst=3*d[0]+3*d[1]+(at+n-1)*d[2]+127*d[3]
            try demand(hiSrc<a.count/2 && hiDst<b.count/2,"KV strides")
            let input=a.baseAddress!.assumingMemoryBound(to:Float16.self)
            let output=b.baseAddress!.assumingMemoryBound(to:Float16.self)
            for i in 0..<16 {
                let x=input+(i/4)*s[0]+(i%4)*s[1]
                let y=output+(i/4)*d[0]+(i%4)*d[1]+at*d[2]
                for t in 0..<n {
                    let v=x+t*s[2],w=y+t*d[2]
                    if bulk && s[3]==1 && d[3]==1 {
                        var invalid=SIMD8<UInt16>.zero
                        let r=UnsafeRawPointer(v)
                        for k in 0..<16 {
                            let exp=r.loadUnaligned(fromByteOffset:k*16,as:SIMD8<UInt16>.self) & 0x7c00
                            invalid.replace(with:exp,where:exp .> invalid)
                        }
                        guard invalid.max()<0x7c00 else {throw ExampleError("cache invalid")}
                        memcpy(w,v,256)
                    } else {
                        for j in 0..<128 {
                            let f=v[j*s[3]]
                            guard f.isFinite else {throw ExampleError("cache invalid")}
                            w[j*d[3]]=f
                        }
                    }
                }
            }
        }
    }
}
func surfaceCopy(_ src:MLMultiArray)throws->MLMultiArray{
    let shape=src.shape.map(\.intValue)
    let dst=try surface(shape)
    let width=shape.last!
    try src.withUnsafeBytes{input in
        let s=src.strides.map(\.intValue)
        try dst.withUnsafeMutableBytes{out,d in
            try demand(s.last==1 && d.last==1 && shape.count==4,"layout")
            for i in 0..<shape[0]{
                for j in 0..<shape[1]{
                    for k in 0..<shape[2]{
                        let si=i*s[0]+j*s[1]+k*s[2]
                        let di=i*d[0]+j*d[1]+k*d[2]
                        try demand((si+width)*2<=input.count && (di+width)*2<=out.count,"surface bounds")
                        memcpy(out.baseAddress!.advanced(by:di*2),input.baseAddress!.advanced(by:si*2),width*2)
                    }
                }
            }
        }
    }
    return dst
}
