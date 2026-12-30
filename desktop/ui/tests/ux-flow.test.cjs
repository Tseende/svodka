const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const src=name=>fs.readFileSync('public/static/'+name+'.js','utf8');
const html=fs.readFileSync('app/legacy.html','utf8');
function fn(source,name){const start=source.search(new RegExp('^(async )?function '+name+'[(]','m'));assert.ok(start>=0);return source.slice(start,source.indexOf('\n}',start)+2);}
test('entry point distinguishes raw transcript, corrected transcript, and report',()=>{
 const handlers=new Map(), requested=[];
 const nodes={resultReport:{checked:false}, transcriptEdition:{value:'raw'}};
 const ctx={
  currentInputMode:'record', CALL_CLEANUP_STORAGE_KEY:'cleanup', localStorage:{getItem:()=> 'true'},
  document:{getElementById:id=>nodes[id] || {addEventListener:(event,handler)=>handlers.set(id,handler)},querySelectorAll:()=>[]},
  startAnalysis:(...args)=>requested.push(args)
 };
 vm.runInNewContext(src('modules/prefs'),ctx);
 vm.runInNewContext(src('app').slice(src('app').indexOf('function bindDesktopActions()'),src('app').indexOf("audioInput.addEventListener('change'")),ctx);
 assert.match(html,/type="radio" name="meetingResult" id="resultText"[^>]+checked[^>]*><span>Только текст/);
 assert.match(html,/type="radio" name="meetingResult" id="resultReport"[^>]*><span>Текст и итоги/);
 assert.match(html,/value="corrected">С правками ИИ/);
 const submit=handlers.get('analyzeBtn');
 submit();
 nodes.transcriptEdition.value='corrected';
 submit();
 nodes.resultReport.checked=true;
 submit();
 ctx.localStorage.getItem=()=> 'false';
 submit();
 nodes.resultReport.checked=false;
 submit();
 assert.deepEqual(requested,[[true,undefined,false],[true,undefined,true],[false,undefined,true],[false,undefined,false],[true,undefined,false]]);
});
test('explicit raw action never confirms the text route even with cleanup enabled',async()=>{
 const analyze=vm.runInNewContext(fn(src('app'),'analyzeAudio')+'\nanalyzeAudio',{
 FormData,MIN_RECORDING_BYTES:1,transcriptionModeSelect:{value:'local'},CLOUD_TRANSCRIPTION_MODE:'cloud',analysisType:{value:'Arbitrary'},lengthMode:{value:'Medium'},cleanupEnabled:()=>true,
 confirmTextDestination:async()=>assert.fail('raw action must not send text'),feedProgressStep(){},submitAudioJob:f=>f
 });
 const result=await analyze(true,{file:new Blob(['demo']),cleanup:false});
 assert.equal(result.get('cleanup_transcript'),'false');assert.equal(result.has('confirmed_text_route'),false);
});
test('history failure with cached rows shows a retry state, not invisible console-only failure',async()=>{
 const nodes={historyList:{children:[{}]},historyMoreBtn:{},historyLoadStatus:{hidden:true}};
 const context={document:{getElementById:id=>nodes[id]},historyLoadToken:0,historyOffset:0,historyQuery:'',oldestFirst:false,HISTORY_LIMIT:30,meetingLibrary:{folder:''},URLSearchParams,API_BASE_URL:'',
 fetch:async()=>({ok:false}),console:{error(){}},historyElement:(tag,cls,text)=>({textContent:text}),renderHistoryLoadStatus:(message)=>{nodes.historyLoadStatus.hidden=!message;nodes.historyLoadStatus.textContent=message}};
 await vm.runInNewContext(fn(src('modules/results'),'loadHistory')+'\nloadHistory()',context);
 assert.equal(nodes.historyLoadStatus.hidden,false);assert.match(nodes.historyLoadStatus.textContent,/предыдущ/);
});
test('visible transcript editing and explicit recovery of original ASR are present',()=>{
 assert.match(src('modules/review'),/restore_raw/);
 assert.match(src('modules/review'),/Править расшифровку/);
 assert.match(src('modules/review'),/raw_available/);
});
test('recording stop, folder navigation and meeting timestamp affordances are explicit',()=>{
 assert.match(src('modules/call-voice'),/setControl\('stop', 'Завершить запись'\)/);
 assert.match(html,/id="folderActions"/);
 assert.match(src('modules/library'),/В папке пока нет встреч/);
 assert.match(src('modules/results'),/history-time/);
});
test('model selection gives an explicit reuse choice and moves to the appropriate key',()=>{
 const settings=fs.readFileSync('app/settings.html','utf8');
 assert.match(settings,/id="reuseAnalysisModel"/);
 assert.match(src('settings-window'),/selectKeyProvider\(event.target.value\)/);
});
test('restore raw checks revision and requires confirmation; no action for older meetings',async()=>{
 const actions=[], requests=[], prompts=[];
 const element=(tag,cls,text)=>({tag,cls,textContent:text,children:[],append(...children){this.children.push(...children)},setAttribute(){},disabled:false});
 const body={isConnected:true,closest:()=>({}),before:el=>actions.push(el)};
 const context={historyElement:element,currentAnalysisId:9,analysisInProgress:false,
 libraryRequest:async(...args)=>requests.push(args),
 loadHistory:()=>{},loadAnalysisDetail:async()=>true,selectResultView:()=>{},
 confirm:message=>{prompts.push(message);return prompts.length>1},showError:assert.fail};
 const review=vm.runInNewContext(src('modules/review')+'\ntranscriptReview',context);
 review.set({source_kind:'audio',revision:4,raw_available:0},9);await review.enable(body,'approximate');
 assert.ok(!actions[0].children.find(el=>el.textContent==='Восстановить исходную расшифровку'));
 review.set({source_kind:'audio',revision:4,raw_available:1},9);await review.enable(body,'approximate');
 const raw=actions[1].children.find(el=>el.textContent==='Восстановить исходную расшифровку');
 await raw.onclick();assert.equal(requests.length,0);
 await raw.onclick();assert.match(prompts[1],/Ручные правки будут отменены/);
 assert.equal(requests[0][0],'history/9/edit');assert.equal(requests[0][1],'POST');
 assert.deepEqual({...requests[0][2]},{revision:4,action:'restore_raw'});
});
test('failed service check reports a visible recovery instruction and does not claim connected',async()=>{
 const statuses=[];
 const app=src('app');
 assert.match(app,/async function checkLocalService/);
 const context={API_BASE_URL:'',fetch:async()=>({ok:false}),console:{warn(){}},serviceReady:false,serviceChecking:false,
 updateServiceStatus:message=>statuses.push(message),renderHistoryLoadStatus:message=>statuses.push(message),
 document:{getElementById:()=>null}};
 await vm.runInNewContext(fn(app,'checkLocalService')+'\ncheckLocalService()',context);
 assert.equal(context.serviceReady,false);assert.ok(statuses.some(s=>s.includes('Локальный сервис не отвечает')));
});

test('folder drop only moves internal meetings and respects capture and MCP cancellation',async()=>{
 const library=src('modules/library');
 const code=library.slice(library.indexOf('    function enableDrop('),library.indexOf('    function addMove('));
 const moves=[],scope={disabled:false},row={classList:{add(){},remove(){}}};
 const context={scope,draggedMeeting:null,confirm:()=>false,moveMeeting:(item,dest)=>moves.push([item.id,dest.id]),showError:assert.fail};
 vm.runInNewContext(code,context);
 const event={preventDefault(){},dataTransfer:{}};
 context.enableDrop(row,{id:5,shared:true});
 await row.ondrop(event);
 context.draggedMeeting={id:1,folder_id:3};
 await row.ondrop(event);
 assert.deepEqual(moves,[]);
 context.confirm=()=>true;
 context.draggedMeeting={id:1,folder_id:3};
 scope.disabled=true;
 await row.ondrop(event);
 assert.deepEqual(moves,[]);
 scope.disabled=false;
 await row.ondrop(event);
 await row.ondrop(event);
 assert.deepEqual(moves,[[1,5]]);
});

test('root lists unfiled meetings, search includes folders regardless of draft destination',async()=>{
 const requests=[];
 const nodes={historyList:{},historyMoreBtn:{},looseTitle:{}};
 const ctx={document:{getElementById:id=>nodes[id]},historyLoadToken:0,historyOffset:30,historyQuery:'',oldestFirst:false,HISTORY_LIMIT:30,meetingLibrary:{folder:'12'},URLSearchParams,API_BASE_URL:'',
 fetch:async url=>{requests.push(new URL(url,'http://localhost').searchParams);return {ok:true,json:async()=>({status:'success',history:[]})}},
 renderHistory(){},renderHistoryLoadStatus(){},loadTranscriptHits(){}};
 const load=vm.runInNewContext(fn(src('modules/results'),'loadHistory')+'\nloadHistory',ctx);
 await load({append:true});
 assert.equal(requests[0].get('unfiled'),'true');
 assert.equal(requests[0].get('offset'),'30');
 assert.equal(requests[0].has('folder_id'),false);
 ctx.historyQuery='план';
 await load();
 assert.equal(requests[1].get('q'),'план');
 assert.equal(requests[1].has('unfiled'),false);
 assert.equal(requests[1].has('folder_id'),false);
});
