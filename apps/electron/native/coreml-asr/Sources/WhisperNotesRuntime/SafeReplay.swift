import Foundation
import CoreML
// Screening only. Full greedy always runs for saved recordings. Each request is isolated.
// Ambiguous prefix or tail logits after a changed execution path discard the entire
// draft. Recompute from the original prefill and exactly the same fresh acoustic input.
struct SafeReplay {
    let model:MLModel
    let table:WNLookup
    let width:Int
    let threshold:Float
    let tail:MLModel?
    init(path:URL,root:URL,width:Int,threshold:Float,fastTail:Bool=false)throws {
        try demand(width==4,"block width")
        let c=MLModelConfiguration()
        c.computeUnits = .cpuAndNeuralEngine
        c.functionName="join4"
        model=try MLModel(contentsOf:path.appendingPathComponent("Frontier.mlmodelc"),configuration:c)
        if fastTail{
            let t=MLModelConfiguration()
            t.computeUnits = .cpuAndNeuralEngine
            t.functionName="fresh"
            tail=try MLModel(contentsOf:path.appendingPathComponent("Frontier.mlmodelc"),configuration:t)
        }else{tail=nil}
        table=try WNLookup(root:root);self.width=width;self.threshold=threshold
    }
    func replay(_ r:Recognizer,_ mel:[Float],_ w:Window,_ prompt:[Int],_ prior:[Int])throws->([Int],Int,Bool,Float,Bool){
        let ctx=try autoreleasepool{try r.encode(mel,w).0}
        let pp=try zeros([6],.int32)
        for i in prompt.indices{pp[i]=NSNumber(value:prompt[i])}
        var pref=ctx;pref["prompt"]=pp
        let initial=try predict(r.prefill,pref)
        var issued=0
        var minimum=Float.greatestFiniteMagnitude
        // Keep the source of any fallback unmodified. Discard the speculative buffer first.
        func generate(_ verify:Bool)throws->[Int]?{
            let state:DecoderCache
            var ids=[Int]()
            var next:Int
            if verify {
                let geom=Geometry("block",[1,1,0,438,352])
                let call=try BlockCall(geom,model,width:width,table:table,cross:ctx,valid:w.validEncoder)
                next=try call.load(initial)
                while next != 3 && ids.count+1<prior.count && ids.count<346 && next==prior[ids.count] {
                    try Task.checkCancellation()
                    let count=min(width,min(346,prior.count)-ids.count)
                    if count<2{break}
                    let q=Array(prior[ids.count..<(ids.count+count)])
                    let z=try autoreleasepool{try call.generate(q,at:6+ids.count)}
                    minimum=min(minimum,call.lowest)
                    if minimum<threshold{return nil}
                    ids.append(contentsOf:q.prefix(z.taken))
                    next=z.next
                    if z.taken<count{break}
                }
                issued=ids.count
                state=DecoderCache(verified:call)
            }else{
                state=try DecoderCache()
                next=try state.consume(initial,at:0)
            }
            var input=ctx
            input["self_keys"]=state.keys;input["self_values"]=state.values
            let tok=try zeros([1],.int32),pos=try zeros([1],.int32)
            let fast=verify && tail != nil
            let embed=fast ? try zeros([1,1024],.float16):nil
            let phase=fast ? try zeros([1,480],.float16):nil
            if let embed,let phase {
                input["embedding"]=embed;input["phase_mask"]=phase
            }else{input["token"]=tok;input["position"]=pos}
            while next != 3 && ids.count<346 {
                try Task.checkCancellation()
                let p=6+ids.count
                if let embed,let phase{
                    try demand((0..<16384).contains(next) && (6...351).contains(p),"tail bounds")
                    table.word(next,to:embed);table.phase(p,to:phase,context:352)
                }else{tok[0]=NSNumber(value:next);pos[0]=NSNumber(value:p)}
                ids.append(next)
                next=try autoreleasepool{
                    let result=try predict((fast ? tail : nil) ?? r.step,input)
                    if verify && (issued>0 || fast) {
                        let z=try output(result,"logits",[1,16384],type:.float32)
                        let stride=z.strides[1].intValue
                        let score=try withExtendedLifetime(z){try bestAndGap(z.dataPointer.assumingMemoryBound(to:Float.self),stride)}
                        minimum=min(minimum,score.1)
                        try state.append(output(result,"new_keys",[4,4,1,128]),to:state.keys,position:p)
                        try state.append(output(result,"new_values",[4,4,1,128]),to:state.values,position:p)
                        return score.0
                    }
                    return try state.consume(result,at:p)
                }
                if verify && minimum<threshold {return nil}
            }
            guard next==3 else{throw ExampleError("unexpected cap on preview")}
            return ids
        }
        if let ids=try autoreleasepool(invoking:{try generate(true)}) {return(ids,issued,false,minimum,false)}
        guard let ids=try autoreleasepool(invoking:{try generate(false)})else{throw ExampleError("no fallback")}
        return(ids,0,false,minimum,true)
    }
}
@inline(__always) func bestAndGap(_ row:UnsafePointer<Float>,_ stride:Int)throws->(Int,Float){
    var best:Float = -.infinity,second:Float = -.infinity,idx=0
    for k in 0..<16384 {
        let v=row[k*stride]
        guard v.isFinite else{throw ExampleError("nonfinite score")}
        if v>best{second=best;best=v;idx=k}else if v>second{second=v}
    }
    return(idx,best-second)
}
