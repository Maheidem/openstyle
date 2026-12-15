// Copyright 2026 Whisper Notes · Apache-2.0
// Bounded two-stage overlap. There is never more than one pending input or one
// pending timestamp call. Each queue has its own Core ML model instances.
// Draining on all return paths prevents an inference from outliving its recording.
import Foundation
import CoreML

private final class Ahead<T>: @unchecked Sendable {
    private let group = DispatchGroup()
    private var answer: Result<T,Error>?
    init(queue: DispatchQueue, work:@escaping ()throws->T){
        group.enter()
        queue.async {
            self.answer=Result {try autoreleasepool {try work()}}
            self.group.leave()
        }
    }
    func wait(){group.wait()}
    func get()throws->T{
        group.wait()
        guard let v=answer else{throw Failure("worker")}
        return try v.get()
    }
}
private struct Features {
    let window:Window
    let mel:[Float]
    let prompt:[Int]
    let read:Double
    let seconds:Double
}
private struct Inputs {
    let ctx:[String:MLMultiArray]
    let timing:TimingInput
    let prefill:MLFeatureProvider
    let read:Double
    let seconds:Double
}
extension WindowSchedule {
    private func features(_ v:MeasuringWindow)throws->Features{
        let t=stamp()
        let pcm=try v.read()
        let t1=stamp()
        let w=try Window(samples:pcm.count)
        let m=try fe.features(pcm,window:w)
        let p=try vocab.prompt(v.item.lang, clean: v.item.clean)
        return Features(window:w,mel:m,prompt:p,read:t1-t,seconds:stamp()-t1)
    }
    private func encodeReady(_ a:Features)throws->Inputs{
        let t=stamp()
        var (ctx,ti)=try r.encode(a.mel,a.window)
        let pp=try zeros([6],.int32)
        try require(a.prompt.count==6,"prompt")
        for k in a.prompt.indices{pp[k]=NSNumber(value:a.prompt[k])}
        ctx["prompt"]=pp
        let pf=try predict(r.prefill,ctx)
        return Inputs(ctx:ctx,timing:ti,prefill:pf,read:a.read,seconds:a.seconds+stamp()-t)
    }
    private func preparedOutput(_ clip:BenchClip,_ ids:[Int],_ timing:TimingInput,_ cap:Bool)throws->(LabOutput,Double){
        let t=stamp()
        let text=try vocab.transcript(ids)
        let a=r.timer.align(timing,words:vocab.timing.targets(text,language:clip.lang))
        let x=Hypothesis(end:stamp(),text:text.text,tokens:ids.count,bucket:"batch",words:a.words.map{($0.text,$0.start,$0.end)},note:a.warning ?? "",cap:cap,protocolPhase:a.status.rawValue,ids:ids,probabilities:[],stages:[:],ctc:a.words.map{[$0.ctc_start,$0.ctc_end]})
        return (LabOutput(clip:clip,x:x,ready:stamp()),stamp()-t)
    }
    func overlap(_ all:[MeasuringWindow],_ thermal:Int,_ mode:Int,_ stat:inout BatchProfile)throws->[LabOutput]{
        let width=spec.lanes
        let permitMel=mode&1>0
        let permitEncoding=mode&2>0
        let permitAlignment=mode&4>0
        let reorder=mode&8>0
        let input=reorder ? all.enumerated().sorted { a,b in
            if a.element.item.frames==b.element.item.frames{return a.offset<b.offset}
            return a.element.item.frames>b.element.item.frames
        }.map{$0.element}:all
        let front=DispatchQueue(label:"app.whispernotes.lab.next",qos:.userInitiated)
        let end=DispatchQueue(label:"app.whispernotes.lab.ready",qos:.userInitiated)
        var pending:Ahead<Features>?,encoded:Ahead<Inputs>?,prior:Ahead<(LabOutput,Double)>?
        defer {pending?.wait();encoded?.wait();prior?.wait()}
        var finished=[LabOutput]()
        var completed=0
        func drain(_ budget:inout BatchProfile)throws{
            if let result=try prior?.get(){
                budget.alignment+=result.1
                finished.append(result.0)
                prior=nil
            }
        }
        func complete(_ v:BenchClip,_ ids:[Int],_ clock:TimingInput,_ cap:Bool,_ budget:inout BatchProfile)throws{
            try drain(&budget)
            if permitAlignment{
                prior=Ahead(queue:end) {try self.preparedOutput(v,ids,clock,cap)}
            }else{
                let result=try preparedOutput(v,ids,clock,cap)
                budget.alignment+=result.1
                finished.append(result.0)
            }
            completed+=1
        }
        func queue(_ i:Int){
            guard i<input.count else{return}
            let source=input[i]
            if permitEncoding {
                encoded=Ahead(queue:front){try self.encodeReady(self.features(source))}
            }else if permitMel{
                pending=Ahead(queue:front){try self.features(source)}
            }
        }
        queue(0)
        let batch=try LaneCall(shape:spec,model:r.step,lookup:table)
        var index=0
        var tokens=[Int](repeating:3,count:width)
        var assigned=[Int](repeating:-1,count:width)
        var clocks=[TimingInput?](repeating:nil,count:width)
        var pieces=[[Int]](repeating:[],count:width)
        while completed<input.count {
            try check(thermal)
            for i in 0..<width {
                if tokens[i] != 3 && pieces[i].count+6>=spec.context {
                    // Never run two predictions on the same model concurrently.
                    encoded?.wait()
                    try autoreleasepool {
                        let v=input[assigned[i]],audio=try features(v)
                        let (z,heads)=try r.decode(audio.mel,window:audio.window,prompt:audio.prompt,stock:original())
                        try complete(v.item,z.ids,heads,z.truncated,&stat)
                        stat.replays+=1
                    }
                    clocks[i]=nil;assigned[i] = -1;tokens[i]=3
                }
                while tokens[i]==3 {
                    if assigned[i]>=0 {
                        guard let timing=clocks[i]else{throw Failure("timing")}
                        try autoreleasepool{try complete(input[assigned[i]].item,pieces[i],timing,false,&stat)}
                        clocks[i]=nil;assigned[i] = -1
                    }
                    if index==input.count{break}
                    try check(thermal)
                    try autoreleasepool{
                        assigned[i]=index
                        let v=input[index];index+=1
                        let a:Inputs
                        if let job=encoded{
                            a=try job.get();encoded=nil;queue(index)
                        }else{
                            let f=try pending?.get() ?? self.features(v)
                            pending=nil;queue(index)
                            a=try self.encodeReady(f)
                        }
                        tokens[i]=try batch.begin(i,a.ctx,a.prefill)
                        clocks[i]=a.timing;pieces[i]=[]
                        stat.fetch+=a.read;stat.encoder+=a.seconds
                    }
                }
            }
            if completed==input.count {break}
            let t=stamp()
            let positions=pieces.map{6+$0.count}
            try require(tokens.contains{$0 != 3},"stalled")
            for i in 0..<width where tokens[i] != 3 {pieces[i].append(tokens[i])}
            tokens=try autoreleasepool{try batch.run(tokens,positions)}
            stat.count+=1
            stat.decode+=stamp()-t
        }
        try drain(&stat)
        try require(finished.count==input.count && pending==nil && encoded==nil,"incomplete")
        return finished
    }
}
