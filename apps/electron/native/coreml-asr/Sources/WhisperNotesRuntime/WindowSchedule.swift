// Copyright 2026 Whisper Notes · Apache-2.0
// Each utterance gets a fresh prompt, immutable input, independent attention and separate timestamps.
// Any errors throw out the whole call. No partial result may become a saved transcript.
import CoreML
import Foundation
struct MeasuringWindow {
    let item:BenchClip,dir:URL
    func read()throws->[Float]{ try item.samples(dir) }
}
struct BatchProfile {
    var count=0,replays=0,fetch=0.0,encoder=0.0,decode=0.0,alignment=0.0
}
struct LabOutput {
    let clip:BenchClip, x:Hypothesis
    let ready:Double
    func summary(_ phase:String,_ base:Double)throws->[String:Any]{
        let times=x.words.map{[$0.1,$0.2]}
        let labels=x.words.map{$0.0}
        let length=Double(clip.frames)/16000
        let invalid=times.filter{$0[0]<0 || $0[1]<$0[0] || $0[1]>length+0.011 || !$0[0].isFinite || !$0[1].isFinite}.count
        let order=zip(times,times.dropFirst()).filter{$0[0]>$1[0]}.count
        return ["id":clip.id,"sha":clip.sha256,"frames":clip.frames,"lang":clip.lang,"phase":phase,"ready":ready-base,
            "count":x.ids.count,"textSha":hash(Data(x.text.utf8)),"idsSha":x.ids.withUnsafeBytes{hash(Data($0))},
            "labelsSha":hash(try JSONEncoder().encode(labels)),"wordsSha":hash(try JSONEncoder().encode(times)),
            "ctcSha":hash(try JSONEncoder().encode(x.ctc)),"words":labels.count,"truncated":x.cap,
            "empty":x.text.isEmpty,"bounds":invalid,"order":order,"note":x.note,"alignment":x.protocolPhase]
    }
}
final class WindowSchedule {
    let vocab:Vocabulary,fe:Frontend,r:Recognizer,table:WNLookup
    let spec:LaneShape
    let stockURL:URL
    var retry:MLModel?
    init(path:URL,root:URL,method:String,shape:LaneShape)throws {
        spec=shape
        let dir=root.appendingPathComponent("data/model")
        func url(_ name:String)->URL{dir.appendingPathComponent(name+".mlmodelc")}
        vocab=try Vocabulary(directory:dir)
        fe=try Frontend(directory:dir)
        let t=Trial(hints:0,handles:1,alternate:[],style:0,graph:method,backend:"default",decoder:method)
        stockURL=url("NanoDecoderStep")
        r=try Recognizer(directory:dir,encoderURL:url("CohereEncoder"),projectionURL:url("NanoCrossKV"),decoderURL:stockURL,boundaryURL:url("NanoBoundary"),trial:t,frontier:path.appendingPathComponent("Frontier.mlmodelc"))
        table=try WNLookup(root:dir)
    }
    func original()throws->MLModel{
        if let retry{return retry}
        let c=MLModelConfiguration()
        c.computeUnits = .cpuAndNeuralEngine
        c.functionName="main"
        let m=try MLModel(contentsOf:stockURL,configuration:c)
        retry=m
        return m
    }
    func test(_ input:[MeasuringWindow],_ thermal:Int,_ stat:inout BatchProfile)throws->[LabOutput]{
        let width=spec.lanes
        var finished=[LabOutput]()
        func finalize(_ clip:BenchClip,_ ids:[Int],_ timing:TimingInput,_ cap:Bool=false)throws {
            let t=stamp()
            let text=try vocab.transcript(ids)
            let a=r.timer.align(timing,words:vocab.timing.targets(text,language:clip.lang))
            let x=Hypothesis(end:stamp(),text:text.text,tokens:ids.count,bucket:"batch",words:a.words.map{($0.text,$0.start,$0.end)},note:a.warning ?? "",cap:cap,protocolPhase:a.status.rawValue,ids:ids,probabilities:[],stages:[:],ctc:a.words.map{[$0.ctc_start,$0.ctc_end]})
            finished.append(LabOutput(clip:clip,x:x,ready:stamp()))
            stat.alignment+=stamp()-t
        }
        let batch=try LaneCall(shape:spec,model:r.step,lookup:table)
        var index=0
        var tokens=[Int](repeating:3,count:width)
        var assigned=[Int](repeating:-1,count:width)
        var clocks=[TimingInput?](repeating:nil,count:width)
        var pieces=[[Int]](repeating:[],count:width)
        while finished.count<input.count {
            try check(thermal)
            for i in 0..<width {
                if tokens[i] != 3 && pieces[i].count+6>=spec.context {
                    // Buckets are a performance hint only. Retry with the full original decoder.
                    try autoreleasepool {
                        let v=input[assigned[i]],pcm=try v.read()
                        let w=try Window(samples:pcm.count)
                        let (z,heads)=try r.decode(fe.features(pcm,window:w),window:w,prompt:vocab.prompt(v.item.lang, clean: v.item.clean),stock:original())
                        try finalize(v.item,z.ids,heads,z.truncated)
                        stat.replays+=1
                    }
                    clocks[i]=nil;assigned[i] = -1;tokens[i]=3
                }
                while tokens[i]==3 {
                    if assigned[i]>=0 {
                        guard let timing=clocks[i] else{throw Failure("missing timing")}
                        try autoreleasepool{try finalize(input[assigned[i]].item,pieces[i],timing)}
                        clocks[i]=nil;assigned[i] = -1
                    }
                    if index==input.count {break}
                    try check(thermal)
                    try autoreleasepool{
                        assigned[i]=index
                        let v=input[index];index+=1
                        let t0=stamp()
                        let pcm=try v.read()
                        let t=stamp()
                        stat.fetch+=t-t0
                        let w=try Window(samples:pcm.count)
                        let mel=try fe.features(pcm,window:w),prompt=try vocab.prompt(v.item.lang, clean: v.item.clean)
                        var (ctx,ti)=try r.encode(mel,w)
                        let pp=try zeros([6],.int32)
                        try require(prompt.count==6,"prompt")
                        for k in prompt.indices {pp[k]=NSNumber(value:prompt[k])}
                        ctx["prompt"]=pp
                        let pf=try predict(r.prefill,ctx)
                        tokens[i]=try batch.begin(i,ctx,pf)
                        clocks[i]=ti;pieces[i]=[]
                        stat.encoder+=stamp()-t
                    }
                }
            }
            if finished.count==input.count {break}
            let t=stamp()
            let positions=pieces.map{6+$0.count}
            try require(tokens.contains{$0 != 3},"stalled")
            for i in 0..<width where tokens[i] != 3 {pieces[i].append(tokens[i])}
            tokens=try autoreleasepool{try batch.run(tokens,positions)}
            stat.count+=1
            stat.decode+=stamp()-t
        }
        try require(finished.count==input.count,"missing result")
        return finished
    }
}
