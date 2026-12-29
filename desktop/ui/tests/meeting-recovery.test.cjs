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
    constructor(tag, cls, text = '') { Object.assign(this,{tag,cls,textContent:text, children:[], dataset:{}, classList:new Set(), events:{},isConnected:true, disabled:false, hidden:false}); }
    append(...children){this.children.push(...children);}
    replaceChildren(...children){this.children=children;}
    addEventListener(name, fn){this.events[name]=fn;}
    remove(){this.isConnected=false;}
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
    const ctx = vm.createContext({FormData,Blob,DOMException,appIcon:id=>new Node("svg",id),API_BASE_URL:'',AUDIO_JOB_ENDPOINT:'/api/analyze_audio/jobs',CLOUD_TRANSCRIPTION_MODE:'cloud',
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
test('a failed text analysis returns to the intact, focused draft',async()=>{
    const actions = [];
    const textInput = {value:'Несохранённая мысль', focus:()=>actions.push('focus')};
    const {ctx,failures}=harness({
        textInput, hideResults:()=>actions.push('hide'), setInputMode:mode=>actions.push(mode),
        analyzeText:async()=>{throw new Error('Выберите модель');},
        showError:message=>actions.push(message),
    });
    await ctx.runAnalysis({source:{label:'Текст'},textAnalysis:true,text:textInput.value});
    assert.deepEqual(actions,['hide','text','Ошибка анализа: Выберите модель','focus']);
    assert.equal(textInput.value,'Несохранённая мысль');
    assert.equal(ctx.analysisInProgress,false);
    assert.deepEqual(failures,[]);
});
test('declining audio consent returns to the selected file without a failure',async()=>{
    const file = {name:'доклад.mp3'}, modes=[];
    const {ctx,failures}=harness({
        selectedUploadFile:file,hideResults:noop,setInputMode:mode=>modes.push(mode),
        showError:assert.fail,
    });
    ctx.analyzeAudio=async()=>{throw new DOMException('Отмена','ConsentCancelled');};
    await ctx.runAnalysis({source:{label:file.name},uploadedFile:file});
    assert.deepEqual(modes,['upload']);
    assert.equal(ctx.selectedUploadFile,file);
    assert.equal(ctx.analysisInProgress,false);
    assert.deepEqual(failures,[]);
});
test('restoring unfinished calls is read-only and old cloud intent never arms a retry',async()=>{
    const opened=[], {ctx,nodes,calls,prompts}=harness({loadAnalysisDetail:id=>opened.push(id)});
    await ctx.loadRecoveryDrafts();
    assert.deepEqual(calls.map(([url, o])=>[url,o.method||'GET']),[['/api/recording-drafts','GET']]);
    const ui=nodes.recoveryDrafts.all(), name=s=>ui.find(n=>n.textContent===s);
    assert.ok(name('Расшифровка прервана'));
    assert.ok(name('Повторить локально'));
    assert.ok(name('В облаке…'));
    assert.equal(nodes.clearDrafts.hidden,true);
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
    let resets=0;
    ctx.feedStart=()=>resets++;
    await ctx.retryDraft(localDraft,true);
    assert.equal(resets,0);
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
    assert.ok(labels.includes('Открыть текст'));assert.ok(!labels.includes('Повторить локально') && !labels.includes('В облаке…'));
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
test('pasted text and text files require the actual configured destination; stale rejection is never retried',async()=>{
    const {ctx,calls,prompts,settings}=harness({feedProgressStart:noop,feedProgressStep:noop,fetch:async(url,opts)=>{
        calls.push([url,opts]);return Response.json({detail:'Подключение изменилось'},{status:409});
    }});
    vm.runInContext(fn('analyzeText'),ctx);
    settings.analysis_route=null;
    await assert.rejects(ctx.analyzeText('synthetic input'),/выберите подключение/);
    assert.equal(prompts.length,0); assert.equal(calls.length,0);
    settings.analysis_route=route;
    ctx.window.confirm=t=>{prompts.push(t);settings.analysis_route={...route,revision:'different'};return true;};
    await assert.rejects(ctx.analyzeText('',{text:async()=> 'synthetic file data'}),/изменилось/);
    assert.equal(calls.length,1); assert.equal(calls[0][0],'/api/analyze_text');
    assert.equal(calls[0][1].body.get('text'),'synthetic file data');
    assert.deepEqual(JSON.parse(calls[0][1].body.get('confirmed_text_route')),route);
    assert.match(prompts[0],/explicit-one.*model-one/);
});
function variantHarness() {
    const h=harness();const feed=source('modules/feed');
    vm.runInContext(feed.slice(feed.indexOf('async function requestReportVariant'),feed.indexOf('// ── Сценарии ──')),h.ctx);
    return h;
}
test('cached variant opens without cloud settings or consent and never sends content',async()=>{
    const {ctx,calls,prompts}=variantHarness();
    ctx.requestSettings=()=>assert.fail('Cached view cannot require settings');
    ctx.fetch=async (url,opts)=>{calls.push([url,opts]);return Response.json({cached:true,variant:{content:'cached-local'}});};
    const result=await ctx.requestReportVariant(3,'summary');
    assert.equal(result.variant.content,'cached-local');assert.equal(prompts.length,0);assert.equal(calls.length,1);
    assert.deepEqual(Object.fromEntries(calls[0][1].body),{variant_type:'summary',cache_only:'true'});
});
test('variant cache miss and force require consent; no fallback or generation when the route is null/stale',async()=>{
    const {ctx,calls,prompts,settings}=variantHarness();
    ctx.fetch=async (url,opts)=>{
        calls.push([url,opts]);
        return opts.body.has('cache_only')
            ? Response.json({code:'text_route_confirmation_required'},{status:409})
            : Response.json({detail:'Подключение изменилось'},{status:409});
    };
    settings.analysis_route=null;
    await assert.rejects(ctx.requestReportVariant(4,'deep_dive'),/выберите подключение/);
    assert.equal(calls.length,1);assert.equal(prompts.length,0);
    assert.ok(!calls[0][1].body.has('confirmed_text_route'));
    settings.analysis_route=route;
    ctx.window.confirm=t=>{prompts.push(t);settings.analysis_route={...route,revision:'different'};return true;};
    await assert.rejects(ctx.requestReportVariant(4,'deep_dive'),/изменилось/);
    assert.equal(calls.length,3); assert.ok(!calls[2][1].body.has('cache_only'));
    assert.deepEqual(JSON.parse(calls[2][1].body.get('confirmed_text_route')),route);
    assert.match(prompts[0],/глубокого разбора/);
    await assert.rejects(ctx.requestReportVariant(4,'summary',{force:true}),/изменилось/);
    assert.equal(calls.length,4);assert.equal(calls[3][1].body.get('force'),'true');
    assert.equal(JSON.parse(calls[3][1].body.get('confirmed_text_route')).revision,'different');
});
function chatHarness() {
    const input={value:'Test question',style:{},focus:noop,closest:()=>({})};
    const h=harness({chatInput:input,chatSendBtn:{},chatSending:false,currentAnalysisId:4,currentAnalysis:'test report',
        feedChipsEl:{},resultTab:()=>({}),selectResultView:noop,feedUser:()=>new Node('div'),animateChatEntrance:noop,showChatThinking:()=>new Node('div'),
        shortModelName:m=>m,showChatReply:noop});
    vm.runInContext(source('modules/chat'),h.ctx);
    return {...h,input};
}
test('chat never uses the report route; missing or changed chat route keeps the typed draft and never silently re-sends',async()=>{
    const {ctx,input,calls,prompts,settings,notes}=chatHarness();
    const chatRoute={...route,provider:'deepseek',model:'chat-specific',upstream:null,revision:'chat-r1'};
    ctx.fetch=async(url,opts)=>{calls.push([url,opts]);return Response.json({detail:'Маршрут изменился'},{status:409});};
    settings.chat_route=null;
    await ctx.sendChatMessage();
    assert.equal(calls.length,0);assert.equal(prompts.length,0);assert.equal(input.value,'Test question');
    settings.chat_route=chatRoute;
    ctx.window.confirm=t=>{prompts.push(t); settings.chat_route={...chatRoute,revision:'new'};return true;};
    await ctx.sendChatMessage();
    assert.equal(calls.length,1); assert.equal(calls[0][0],'/api/analyses/4/chat');
    assert.deepEqual(JSON.parse(calls[0][1].body),{message:'Test question',confirmed_text_route:chatRoute});
    assert.match(prompts[0],/deepseek.*chat-specific/);
    assert.equal(input.value,'Test question'); assert.match(notes.at(-1),/изменился/);
});
test('switching meetings before settings are read cancels the queued chat action without erasing new text',async()=>{
    const {ctx,input,calls,prompts,settings}=chatHarness();
    const gate=promise();ctx.requestSettings=()=>gate.result;
    settings.chat_route=route;
    const pending=ctx.sendChatMessage();
    ctx.currentAnalysisId=5; ctx.feedChipsEl={}; input.value='Different meeting text';
    gate.resolve(settings);await pending;
    assert.equal(calls.length,0);assert.equal(prompts.length,0);assert.equal(input.value,'Different meeting text');
});
test('a capture stopped before any ASR job recovers stereo layout and participant count without reading WAV into UI',async()=>{
    const {ctx,calls,nodes}=harness();
    const d={...localDraft, state:'saved', history_id:null, capture_partial:true, system_audio_present:false,
        intent:{participant_count:6,speaker_layout:'rm_left_employee_right'}};
    ctx.fetch=async (url, opts={})=>{
        calls.push([url,opts]);
        if(url.endsWith('/recording/call-a/jobs'))return Response.json({job_id:'local'},{status:202});
        if(url.endsWith('/jobs/local'))return Response.json({status:'success',transcription:'Test',history_id:10});
        return Response.json({drafts:[d]});
    };
    await ctx.loadRecoveryDrafts();
    assert.ok(nodes.recoveryDrafts.all().some(n=>n.textContent==='Записана только часть разговора.'));
    await ctx.retryDraft(d,false);
    const sent=calls.find(([,o])=>o.method==='POST');
    const fields=JSON.parse(sent[1].body);
    assert.equal(fields.participant_count,'6');assert.equal(fields.speaker_layout,'rm_left_employee_right');
    assert.equal(fields.file,undefined);
    assert.ok(!calls.some(([url])=>url.endsWith('/recording/call-a')));
});

test('studio transcript recovery presents the saved report controls; refresh and retry use the same history entry', async () => {
    const {ctx,notes}=harness();
    const tabs = Object.fromEntries(['transcript','report','chat'].map(k => [k,{hidden:false}]));
    const actions=[]; const selected=[]; const opened=[]; const requests=[]; const reports=[];
    Object.assign(ctx,{
        resultTabs:{hidden:true}, resultTab:key=>tabs[key], selectResultView:v=>selected.push(v),
        feedEl:{}, currentAnalysisTitle:'Test', feedTranscriptionMeta:'', buildTranscriptionMeta:()=>({text:''}),
        feedShowTranscription:()=>({before:n=>actions.push(n)}),feedNode:(...args)=>new Node(...args), feedAppend:n=>actions.push(n),
        updateChatVisibility:noop,loadAnalysisDetail:(id,force)=>opened.push([id,force]),
        requestSavedReport:async id=>{requests.push(id);return {status:'success',analysis:'ОК'};},
        displayResults:(data,blob,{saved})=>reports.push([data.transcription,saved.id]),
    });
    const feed=source('modules/feed');
    vm.runInContext(feed.slice(feed.indexOf('function selectStandaloneTranscriptView()'),feed.indexOf('function feedReset()'))
        + '\n' + fn('renderStandaloneTranscript'),ctx);
    const pending=ctx.renderStandaloneTranscript({transcription:'Test',report_status:'pending'},{historyId:19});
    assert.equal(pending.action.disabled,true);
    actions.at(-1).all().find(x=>x.textContent==='Обновить статус' && !x.hidden).events.click();
    assert.deepEqual(opened, [[19,true]]);
    const failed=ctx.renderStandaloneTranscript({transcription:'Test',metadata:{report_status:'failed'}},{historyId:19});
    const panel=actions.at(-1);
    assert.ok(panel.all().some(n=>n.textContent==='Расшифровка сохранена'));
    const request=ctx.requestSavedReport;
    ctx.requestSavedReport=async()=>{throw new Error('Нет соединения');};
    await failed.action.events.click();
    await failed.action.events.click();
    assert.equal(panel.all().filter(n=>n.textContent==='Нет соединения').length,1);
    assert.equal(notes.length,0);
    ctx.requestSavedReport=request;
    assert.equal(failed.action.textContent,'Повторить отчёт');
    assert.match(failed.action.cls,/\btranscript-action\b/);
    await failed.action.events.click();
    assert.deepEqual(requests,[19]); assert.deepEqual(reports,[['Test',19]]);
    assert.equal(ctx.resultTabs.hidden,false);
    assert.deepEqual(selected,['transcript','transcript']);
    assert.equal(tabs.report.hidden,true); assert.equal(tabs.chat.hidden,true);
});

test('studio player receives exactly the original upload on resume, not the next meeting with the same filename',async()=>{
    const playback=[];
    const {ctx}=harness({
        loadRecoveryDrafts:noop,displayResults:noop,meetingPlayer:{attach:blob=>playback.push(blob)},
        feedStart(){playback.push(null);},
    });
    const original={name:'meeting.wav',contents:'original'};
    const different={name:'meeting.wav',contents:'other'};
    const gate=promise();
    let interrupted=false;
    ctx.analyzeAudio=async()=> 'job-original';
    ctx.pollAudioJob=async()=>{
        if(!interrupted){interrupted=true;throw new Error('test local disconnect');}
        await gate.result;
        return {status:'success',analysis:'OK',history_id:10};
    };
    await ctx.runAnalysis({source:{label:'meeting.wav'},uploadedFile:original});
    assert.equal(ctx.pendingAudioJob.uploadedFile,original);
    ctx.selectedUploadFile=different;
    const second=ctx.runAnalysis(ctx.pendingAudioJob);
    gate.resolve();
    await second;
    assert.deepEqual(playback,[null,null,original]);
    await ctx.runAnalysis({source:{label:'new draft'},draftId:'draft-a',retryFields:ctx.draftRequest(localDraft,false),
        id:'other'});
    assert.deepEqual(playback,[null,null,original,null]);
});

test('recovered recording exports by ID only, cancellation leaves it available and missing audio hides export', async () => {
    const {ctx,nodes,calls} = harness();
    const d = {...localDraft,state:'saved',last_error_code:'capture_recovered',capture_partial:true};
    ctx.fetch = async()=>Response.json({drafts:[d]});
    ctx.window.__openSpeekInvoke = async (command,args)=>{
        calls.push([command,args.recordingId]);
        return calls.length > 1;
    };
    await ctx.loadRecoveryDrafts();
    const ui = nodes.recoveryDrafts.all();
    assert.ok(ui.some(n=>n.textContent==='Восстановлено после сбоя'));
    const download = ui.find(n=>n.className==='icon-button draft-download');
    const status = ui.find(n=>n.cls==='draft-export-status');
    await download.events.click();
    assert.equal(download.disabled,false);
    assert.equal(status.textContent,'');
    await download.events.click();
    assert.equal(status.textContent,'Копия WAV сохранена');
    assert.deepEqual(calls,[['export_recording','call-a'],['export_recording','call-a']]);
    d.state='audio_missing';
    await ctx.loadRecoveryDrafts();
    assert.ok(!nodes.recoveryDrafts.all().some(n=>n.className==='icon-button draft-download'));
    ctx.fetch=async()=>Response.json({drafts:[],recovery_failed:true});
    await ctx.loadRecoveryDrafts();
    assert.equal(nodes.recoveryShelf.hidden,false);
    assert.equal(nodes.recoveryStatus.hidden,false);
});

test('a disconnect during polling resumes the same local job without resending the recording', async () => {
    const {ctx,shown,notes,prompts} = harness({setTimeout:fn=>fn()});
    let submissions=0, polls=0;
    ctx.fetch=async url=>{
        if(url.endsWith('/recording/call-a/jobs')){
            submissions++;
            return Response.json({job_id:'offline'},{status:202});
        }
        if(url.endsWith('/jobs/offline')){
            if(++polls<=3) throw new TypeError('Connection reset');
            return Response.json({status:'success',history_id:44,transcription:'Test'});
        }
        return Response.json({drafts:[localDraft]});
    };
    await ctx.retryDraft(localDraft,false);
    assert.equal(ctx.pendingAudioJob.id,'offline');
    assert.match(notes.at(-1),/Вернуться к обработке/);
    await ctx.runAnalysis(ctx.pendingAudioJob);
    assert.equal(ctx.pendingAudioJob,null);
    assert.equal(submissions,1);
    assert.equal(shown[0].history_id,44);
    assert.equal(prompts.length,0);
});

test('Ollama keeps the exact local route for report and chat without skipping cloud consent', async () => {
    const {ctx,settings,prompts} = harness();
    const local = {provider:'ollama',model:'llama3.1:8b',endpoint:'http://127.0.0.1:11434/api/chat',revision:'local'};
    settings.analysis_route = settings.chat_route = local;
    assert.equal(await ctx.confirmTextDestination('Отчёт'), local);
    assert.equal(await ctx.confirmTextDestination('Чат', {routeKey:'chat_route'}), local);
    await assert.rejects(ctx.confirmTextDestination('Отчёт', {stillCurrent:()=>false}), /изменилась/);
    assert.equal(prompts.length, 0);
    settings.analysis_route = route;
    assert.equal(await ctx.confirmTextDestination('Отчёт'), route);
    assert.equal(prompts.length, 1);
});

test('audio copy pending offers local retention only and keeps the text when discarded',async()=>{
 const pending={...localDraft,state:'audio_copy_pending'};
 const {ctx,nodes,calls}=harness({fetch:async(url,init={})=>{calls.push([url,init]);return url.endsWith('/retain')?new Response(null,{status:204}):Response.json({drafts:[pending]});},loadAnalysisDetail:noop});
 await ctx.loadRecoveryDrafts();
 const ui=nodes.recoveryDrafts.all(), name=s=>ui.find(n=>n.textContent===s);
 assert.ok(name('Сохранить копию аудио'));
 assert.ok(!name('Повторить локально')&&!name('В облаке…'));
 assert.match(ctx.deletionNotice(pending),/текст останется/i);
 await name('Сохранить копию аудио').events.click();
 assert.ok(calls.some(([url,o])=>url.endsWith('/retain')&&o.method==='POST'));
});

test('split recording numbers are visible even when the draft is collapsed',async()=>{
 const split={...localDraft,state:'saved',last_error_code:'capture_split_recovered',last_error_message:'Часть 2 из 3'};
 const {ctx,nodes}=harness({fetch:async()=>Response.json({drafts:[split]})});
 await ctx.loadRecoveryDrafts();
 const summary=nodes.recoveryDrafts.all().find(n=>n.tag==='summary');
 assert.ok(summary.children.some(n=>n.textContent.includes('Часть 2 из 3')));
 assert.ok(summary.children.some(n=>/Восстановлено/.test(n.textContent)));
});
