const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = name => fs.readFileSync('public/static/' + name + '.js', 'utf8');
const app = source('app');
function fn(name) {
    const start = app.search(new RegExp('^(async )?function ' + name + '[(]', 'm'));
    assert.notEqual(start,-1);
    return app.slice(start,app.indexOf('\n}',start)+2);
}
class Node {
    constructor(tag, cls, text = '') { Object.assign(this,{tag,cls,textContent:text, children:[], dataset:{}, events:{},isConnected:true, disabled:false, hidden:false}); }
    append(...children){this.children.push(...children);}
    replaceChildren(...children){this.children=children;}
    addEventListener(name, fn){this.events[name]=fn;}
    querySelectorAll(){return this.children.filter(n=>n.open);}
    all(){return [this,...this.children.flatMap(n=>n instanceof Node?n.all():[])];}
}
const noop = ()=>{};
const localDraft = {id:'call-a',created_at:1700000000,duration_ms:2000,state:'interrupted',history_id:9,
    intent:{transcription_mode:'cloud',transcribe_only:'false',cleanup_transcript:true,confirmed_text_route:{provider:'old'},participant_count:3}};
const audio = {provider:'openrouter',model:'whisper-test',endpoint:'https://test.invalid/audio',revision:'a1'};
const route = {provider:'openrouter',model:'model-one',upstream:'explicit-one',endpoint:'https://test.invalid/text',revision:'r1'};
const promise = () => {let resolve; const result=new Promise(r=>resolve=r);return {result,resolve};};
function harness(overrides={}) {
    const nodes = {}, calls=[], prompts=[], notes=[], shown=[], failures=[], settings={analysis_route:route,cloud_audio_route:audio};
    const get = id=>nodes[id] ||= new Node('div');
    const ctx = vm.createContext({FormData,Blob,API_BASE_URL:'',AUDIO_JOB_ENDPOINT:'/api/analyze_audio/jobs',CLOUD_TRANSCRIPTION_MODE:'cloud',
        document:{getElementById:get,createElement:t=>new Node(t)},window:{confirm:text=>{prompts.push(text);return true;}},
        fetch:async(url, init={})=>{calls.push([url,init]);return Response.json({drafts:[localDraft]});},
        requestSettings:async()=>settings,requestTimeoutSignal:noop, analysisInProgress:false,pendingAudioJob:null,callRecordingId:null,recordedBlob:null,
        canSwitchTranscript:()=>true,startAnalysisWait:()=>({signal:new AbortController().signal,finish:noop}),historyElement:(...args)=>new Node(...args),
        startAudioProgress:noop,hideError:noop,feedStart:noop,updatePrimaryActionState:noop,updateAudioProgress:noop,consumeRecordedAudio:noop,
        displayTranscriptionResult:r=>shown.push(r),feedFail:s=>failures.push(s),feedNote:s=>notes.push(s),feedProgressDone:noop,
        clearTimeout:noop,setTimeout:noop,encodeURIComponent,console:{error:noop},
        loadHistory:noop,analysisType:{value:'Arbitrary'},lengthMode:{value:'Medium'},...overrides});
    vm.runInContext(source('modules/recovery') + '\n' + ['runAnalysis','analyzeAudio','submitAudioJob','pollAudioJob'].map(fn).join('\n'), ctx);
    return {ctx, nodes, calls,prompts,notes,shown,failures,settings};
}
test('restoring unfinished calls is read-only and old cloud intent never arms a retry',async()=>{
    const opened=[], {ctx,nodes,calls,prompts}=harness({loadAnalysisDetail:id=>opened.push(id)});
    await ctx.loadRecoveryDrafts();
    assert.deepEqual(calls.map(([url, o])=>[url,o.method||'GET']),[['/api/recording-drafts','GET']]);
    const ui=nodes.recoveryDrafts.all(), name=s=>ui.find(n=>n.textContent===s);
    assert.ok(name('Расшифровка прервана'));
    assert.ok(!ui.find(n=>n.type==='checkbox').checked);
    name('Открыть текст').events.click();
    assert.deepEqual(opened,[9]);
    assert.deepEqual(Object.fromEntries(ctx.draftRequest(localDraft,false)), {
        source_kind:'call_recording',transcribe_only:'true',cleanup_transcript:'false',transcription_mode:'local',participant_count:'3',
    });
    assert.equal(prompts.length,0);
});
test('double-click starts one local attempt; restarting backend clears disappeared id and reloads durable state', async()=>{
    const {ctx,failures,calls,prompts,nodes}=harness();
    const gate=promise();
    ctx.fetch=async (url, opts={})=>{
        calls.push([url,opts]);
        if(url.includes('/recording/call-a/jobs')) {await gate.result;return Response.json({job_id:'gone'},{status:202});}
        if(url.endsWith('/jobs/gone'))return new Response('Not Found',{status:404});
        return Response.json({drafts:[localDraft]});
    };
    const first=ctx.retryDraft(localDraft,false);
    await ctx.retryDraft(localDraft,false);
    gate.resolve(); await first; await ctx.loadRecoveryDrafts('call-a');
    const writes=calls.filter(([,o])=>o.method==='POST');
    assert.equal(writes.length,1);
    const fields=JSON.parse(writes[0][1].body);
    assert.equal(fields.transcription_mode,'local');assert.equal(fields.confirm_cloud_audio,undefined);
    assert.equal(ctx.pendingAudioJob,null);assert.equal(ctx.analysisInProgress,false);
    assert.match(failures[0],/больше не выполняется/);
    assert.equal(nodes.recoveryDrafts.children[0].open,true);
    assert.equal(prompts.length,0);
});
test('cloud retry requires a fresh audio-route opt-in, pins exact model + nonce, and does not request text actions',async()=>{
    const {ctx,prompts,calls}=harness();
    ctx.fetch=async(url,o={})=>{calls.push([url,o]);return url.endsWith('/jobs')
        ? Response.json({job_id:'job'},{status:202}) : url.endsWith('/job')
        ? Response.json({status:'success',transcription:'A',history_id:12})
        : Response.json({drafts:[]});};
    ctx.window.confirm=t=>{prompts.push(t);return false;};
    await ctx.retryDraft(localDraft,true);
    assert.equal(calls.filter(([,o])=>o.method==='POST').length,0);
    ctx.window.confirm=t=>{prompts.push(t);return true;};
    await ctx.retryDraft(localDraft,true);
    const sent=calls.filter(([,o])=>o.method==='POST');
    assert.equal(sent.length,1);const fields=JSON.parse(sent[0][1].body);
    assert.equal(fields.confirm_cloud_audio,'true');assert.deepEqual(JSON.parse(fields.cloud_audio_route),audio);
    assert.equal(fields.cleanup_transcript,'false');assert.equal(fields.confirmed_text_route,undefined);
    assert.ok(prompts.every(t=>t.includes(audio.model)&&t.includes(audio.provider)));
});
test('saved report retry sends only history id plus the displayed text route and choices; 409 does not fall back',async()=>{
    const {ctx,prompts,calls,settings}=harness();
    ctx.window.confirm=t=>{prompts.push(t);settings.analysis_route={...route,revision:'changed'};return true;};
    ctx.fetch=async(url,o)=>{calls.push([url,o]);return Response.json({}, {status:409});};
    await assert.rejects(ctx.requestSavedReport(3),/настройки изменились/);
    assert.equal(calls.length,1); assert.equal(calls[0][0],'/api/history/3/report');
    assert.deepEqual(JSON.parse(calls[0][1].body),{confirmed_text_route:route,analysis_type:'Arbitrary',length_mode:'Medium'});
    assert.ok(prompts[0].includes(route.upstream));assert.ok(prompts[0].includes(route.model));
});
test('recognition checkpoint and failed-report result never post a second history row',async()=>{
    const {ctx}=harness();let saved=0, exported, titleUpdates=0;
    Object.assign(ctx,{
        updateResultTitle:()=>titleUpdates++, renderAnalysisWarnings:noop, updateChatVisibility:noop,
        renderStandaloneTranscript:(result,config)=>{exported=config.historyId;return {message:{isConnected:true},action:{}}},
        saveAnalysis:()=>{saved++;return {id:123};}, syncRecentSelection:noop,
        resetVariants:noop,renderAnalysisMetadata:noop,feedProgressStep:noop,feedShowReport:()=>({isConnected:true}),
        currentTranscriptExportSource:noop,showResults:noop,setVariantActionsEnabled:noop
    });
    vm.runInContext([fn('displayTranscriptionResult'),fn('displayResults')].join('\n'),ctx);
    await ctx.displayResults({status:'transcribed',transcription:'partial',history_id:8,report_status:'failed'});
    assert.equal(ctx.currentAnalysisId,8);assert.equal(exported,8);
    await ctx.displayResults({status:'success',analysis:'report',transcription:'text',history_id:9,report_status:'ready'});
    assert.equal(ctx.currentAnalysisId,9);assert.equal(saved,0);assert.ok(titleUpdates);
    await ctx.displayTranscriptionResult({transcription:'legacy non-checkpointed source'});
    assert.equal(ctx.currentAnalysisId,123);assert.equal(saved,1);
});
test('missing audio offers its preserved history and no retry; failed deletion does not clear the view',async()=>{
    const {ctx,nodes,prompts}=harness();const d={...localDraft,state:'audio_missing'},requests=[],errors=[];
    ctx.currentAnalysisId=9;
    ctx.showError=s=>errors.push(s);
    ctx.fetch=async(url,o={})=>{requests.push([url,o]);return o.method==='DELETE' ? new Response(null,{status:409}) : Response.json({drafts:[d]});};
    await ctx.loadRecoveryDrafts(); await ctx.deleteRecoveryDrafts(d);
    const labels=nodes.recoveryDrafts.all().map(x=>x.textContent);
    assert.ok(labels.includes('Открыть текст'));assert.ok(!labels.includes('Повторить расшифровку'));
    assert.match(prompts[0],/текст останется/);assert.equal(errors.length,1);assert.equal(ctx.currentAnalysisId,9);
    assert.deepEqual(requests.filter(([,o])=>o.method==='DELETE').map(([u])=>u),['/api/recording-drafts/call-a']);
});
test('a stopped native capture is never re-uploaded from RAM if its durable id is gone',async()=>{
    const {ctx,calls}=harness();ctx.fetch=async(url,o)=>{calls.push([url,o]);return new Response(null,{status:404});};
    const fields=new FormData();fields.append('file',new Blob(['audio']),'capture.wav');
    await assert.rejects(ctx.submitAudioJob(fields,'stale-id'),/404/);
    assert.equal(calls.length,1);assert.equal(calls[0][0],'/api/recording/stale-id/jobs');
});
test('new imported audio and native meetings pin fresh route snapshots; a declined text action never submits audio',async()=>{
    const {ctx,prompts,settings}=harness({
        MIN_RECORDING_BYTES:1,recordedSpeakerLayout:'mixed',recordedParticipantCount:2,
        callRecordingId:'durable',analysisType:{value:'Arbitrary'},lengthMode:{value:'Medium'},
        transcriptionModeSelect:{value:'local'},cleanupEnabled:()=>false,feedProgressStep:noop,
    });
    const submissions=[];
    ctx.submitAudioJob=(form,id)=>submissions.push([form,id]);
    const file=new Blob(['synthetic']);
    await ctx.analyzeAudio(true,{file});
    assert.equal(prompts.length,0); assert.equal(submissions[0][0].get('confirmed_text_route'),null);
    await ctx.analyzeAudio(false,{file});
    assert.deepEqual(JSON.parse(submissions[1][0].get('confirmed_text_route')),route);
    assert.equal(submissions[1][0].has('cloud_audio_route'),false);
    ctx.transcriptionModeSelect.value='cloud'; ctx.cleanupEnabled=()=>true;
    ctx.window.confirm=t=>{prompts.push(t);return t.includes(audio.model);};
    await assert.rejects(ctx.analyzeAudio(true,{recording:file}),/Отправка текста отменена/);
    assert.equal(submissions.length,2);
    ctx.window.confirm=t=>{prompts.push(t);return true;};
    settings.cloud_audio_route={...audio,revision:'brand-new'};
    await ctx.analyzeAudio(true,{recording:file});
    assert.equal(submissions[2][1],'durable');
    assert.deepEqual(JSON.parse(submissions[2][0].get('cloud_audio_route')),settings.cloud_audio_route);
    assert.deepEqual(JSON.parse(submissions[2][0].get('confirmed_text_route')),route);
});
