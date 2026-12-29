const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function moduleSource(name) {
    return fs.readFileSync('public/static/modules/' + name + '.js', 'utf8');
}
class Element {
    constructor(tag, cls, text) {
        this.tag = tag;
        this.className = cls;
        this.textContent = text;
        this.dataset = {};
        this.children = [];
    }
    append(...children) { this.children.push(...children); }
    setAttribute(key, value) { this[key] = value; }
    replaceChildren(...children) { this.children = children; }
    querySelector() { return null; }
    get lastElementChild() { return this.children.at(-1); }
}
const noop = () => {};

test('batch captures one destination, continues after failure, cancels and retries individual files', async () => {
    const panel = new Element();
    const rows = () => panel.lastElementChild.children;
    const button = index => rows()[index].lastElementChild;
    const jobs = [];
    const scope = {folder:'41'};
    const queue = vm.runInNewContext(moduleSource('queue') + '\nimportQueue', {
        document: { getElementById: () => panel },
        historyElement: (...args) => new Element(...args),
        analysisInProgress:false, recoveryDeleting:false, pendingAudioJob:null,
        showSelectedFile:noop, isTextFile:() => false, fileInfo:{}, hideError:noop, showError:assert.fail,
        updatePrimaryActionState:noop, loadHistory:noop, requestTimeoutSignal:noop, FormData,
        transcriptionModeSelect:{value:'local'}, analysisType:{value:'Arbitrary'}, lengthMode:{value:'Medium'},
        CLOUD_TRANSCRIPTION_MODE:'cloud', cleanupEnabled:() => true, meetingLibrary:scope,
        async submitAudioJob(fields) {
            assert.equal(fields.get('folder_id'),'41');
            assert.equal(fields.get('batch'),'true');
            assert.equal(fields.get('transcribe_only'),'true');
            assert.equal(fields.get('confirmed_text_route'),null);
            assert.equal(fields.get('cleanup_transcript'),'false');
            scope.folder = '99';
            jobs.push(fields.get('file').name);
            return String(jobs.length);
        },
        async pollAudioJob(id,signal,progress) {
            progress({progress:{phase:'transcribing'}},true);
            progress({},false);
            if (id === '1') throw Object.assign(new Error('Нет речи'),{httpStatus:422});
            return {status:'success',history_id:Number(id)};
        },
    });
    const files = ['first','second','third'].map(s=>new File(['test'],s+'.wav'));
    queue.select(files);
    for (const index of [0,1,2]) await button(index).onclick();
    assert.equal(queue.finished,true);
    await queue.run(true,undefined,false);
    assert.equal(jobs.length,0);
    button(0).onclick();
    button(2).onclick();
    assert.equal(queue.finished,false);
    await queue.run(true,undefined,false);
    assert.deepEqual(jobs,['first.wav','third.wav']);
    assert.equal(queue.fileFor(2),files[2]);
    assert.deepEqual(rows().map(el=>el.dataset.state),['failed','cancelled','done']);
    button(0).onclick();
    while (queue.running) await new Promise(resolve=>setImmediate(resolve));
    assert.deepEqual(jobs,['first.wav','third.wav','first.wav']);
    assert.equal(queue.fileFor(3),files[0]);
    queue.forget(3);
    assert.equal(queue.fileFor(3),undefined);
    assert.equal(queue.fileFor(null),undefined);
    assert.equal(queue.fileFor(undefined),undefined);
    assert.equal(rows()[0].children[1].textContent,'Удалено из истории');
    assert.equal(button(0).textContent,'Повторить');
    assert.equal(queue.fileFor(2),files[2]);
    queue.clear();
    assert.equal(queue.fileFor(2),undefined);
});

test('segment playback uses millisecond boundaries and rejects late audio from another meeting',async () => {
    let finish;
    const response = new Promise(resolve => {finish = resolve;});
    const listeners = {};
    let timer;
    const audio = {paused:true,addEventListener:(key,handler)=>listeners[key]=handler,
        pause(){this.paused=true;}, play(){this.paused=false;}, removeAttribute:noop, load:noop};
    const panel = {querySelector:k=>k==='audio'?audio:{}};
    const player = vm.runInNewContext(moduleSource('meeting-player') + '\nmeetingPlayer',{
        document:{querySelector:()=>panel},matchMedia:noop,createVoiceRibbon:noop,fetch:()=>response,
        URL:{createObjectURL:f=>f,revokeObjectURL:noop},setInterval:fn=>{timer=fn;return 1;},clearInterval:()=>{timer=null;},
    });
    const button = {isConnected:true,classList:{remove:noop,add:noop}};
    const cue = {start_ms:1370,end_ms:2060};
    player.restore(4,null,true);
    const late = player.fragment(cue,button);
    player.attach('current');
    finish({ok:true,blob:async()=>'other'});
    await late;
    assert.equal(audio.src,'current');
    assert.equal(audio.paused,true);
    await player.fragment(cue,button);
    assert.equal(audio.currentTime,1.37);
    audio.currentTime=2.06;
    timer();
    assert.equal(audio.paused,true);
    assert.equal(timer,null);
    await player.fragment(cue,button);
    assert.equal(audio.currentTime,1.37);
    await player.fragment(cue,button);
    assert.equal(audio.paused,true);
});

test('declining corrected batch keeps every file waiting and permits explicit raw retry without text consent',async()=>{
 const panel=new Element();let prompts=0;const submitted=[];
 const queue=vm.runInNewContext(moduleSource('queue')+'\nimportQueue',{
  document:{getElementById:()=>panel},historyElement:(...args)=>new Element(...args),
  analysisInProgress:false,recoveryDeleting:false,pendingAudioJob:null,showSelectedFile:noop,isTextFile:()=>false,fileInfo:{},hideError:noop,showError:assert.fail,updatePrimaryActionState:noop,loadHistory:noop,requestTimeoutSignal:noop,FormData,DOMException,
  transcriptionModeSelect:{value:'local'},analysisType:{value:'Arbitrary'},lengthMode:{value:'Medium'},CLOUD_TRANSCRIPTION_MODE:'cloud',cleanupEnabled:()=>true,meetingLibrary:{folder:''},
  confirmTextDestination:async()=>{prompts++;throw new DOMException('Отмена','ConsentCancelled');},
  submitAudioJob:async fields=>{submitted.push(fields);return String(submitted.length);},
  pollAudioJob:async id=>({status:'success',history_id:Number(id)})
 });
 queue.select(['one','two'].map(t=>new File(['test'],t+'.wav')));
 await queue.run(true,undefined,true);
 assert.equal(prompts,1);assert.equal(submitted.length,0);assert.equal(queue.finished,false);
 await queue.run(true,undefined,false);
 assert.equal(prompts,1);assert.equal(submitted.length,2);
 assert.ok(submitted.every(form=>form.get('cleanup_transcript')==='false'&&!form.has('confirmed_text_route')));
});
