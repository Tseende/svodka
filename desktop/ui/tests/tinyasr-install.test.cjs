const {test} = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const code = fs.readFileSync(path.join(__dirname,'../public/static/settings-window.js'),'utf8').split('// The model is downloaded only upon the user\'s request. The GPL CLI is separate.')[1];
const tick = () => new Promise(resolve => setImmediate(resolve));
function harness(initial, after = []) {
    const nodes = new Map(), calls = [], opens = [];
    function getElementById(id) {
        if (!nodes.has(id)) nodes.set(id,{textContent:'',disabled:false,hidden:false,dataset:{},listeners:{},addEventListener(key,fn){this.listeners[key]=fn},removeAttribute(){}});
        return nodes.get(id);
    }
    let requested = false;
    const context = vm.createContext({document:{getElementById},AbortSignal,Date,Math,Promise,setTimeout:resolve=>resolve(),openProviderPage:async url=>opens.push(url),fetch:async(url,options)=>{
        calls.push([url,options.method || 'GET']);
        if (options.method==='POST') {requested=true;return {ok:true};}
        return {ok:true,json:async()=>requested ? (after.shift() || initial) : initial};
    }});
    vm.runInContext(code,context);
    return {getElementById,calls,opens};
}
const base={state:'idle',helper_available:false,runtime_download_available:true,total_install_bytes:37e6,source_url:'https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-tinyasr-source-darwin-x86_64.tar.gz'};
test('TinyASR never downloads at settings startup; one click downloads helper and models',async()=>{
    const h=harness(base,[{...base,state:'downloading',component:'runtime',downloaded_bytes:100,total_bytes:37e6},{...base,state:'downloading',component:'model',downloaded_bytes:150,total_bytes:37e6},{...base,state:'ready',helper_available:true}]);
    await tick();
    assert.deepEqual(h.calls.map(x=>x[1]),['GET']);
    assert.equal(h.getElementById('tinyAsrDownload').disabled,false);
    h.getElementById('tinyAsrDownload').listeners.click();
    await tick();
    assert.equal(h.calls.filter(x=>x[1]==='POST').length,1);
    assert.equal(h.getElementById('tinyAsrStatus').textContent,'TinyASR готов к работе');
    assert.equal(h.getElementById('tinyAsrDownload').disabled,false);
    const source=h.getElementById('tinyAsrSource');
    source.listeners.click({currentTarget:source}); await tick();
    assert.deepEqual(h.opens,[base.source_url]);
});
test('development build missing a helper disables installation rather than reporting ready',async()=>{
    const h=harness({...base,runtime_download_available:false,source_url:null});await tick();
    assert.equal(h.getElementById('tinyAsrDownload').disabled,true);
    assert.equal(h.getElementById('tinyAsrSource').hidden,true);
    assert.match(h.getElementById('tinyAsrPath').textContent,/сборке для разработки/);
});

test('TinyASR status and license are placed in distinct grid rows',()=>{
 const css=fs.readFileSync(path.join(__dirname,'../public/static/studio.css'),'utf8');
 assert.match(css,/#tinyAsrStatus\s*\{[^}]*grid-row\s*:\s*2/);
 assert.match(css,/#tinyAsrHelper\s*\{[^}]*grid-row\s*:\s*3/);
 assert.match(css,/#tinyAsrPath\s*\{[^}]*grid-row\s*:\s*4/);
});

test('model-specific settings stay hidden until the selected local model needs them',()=>{
 const html=fs.readFileSync(path.join(__dirname,'../app/settings.html'),'utf8');
 assert.match(html,/<div class="settings-field" id="tinyAsrLanguageField" hidden>/);
 assert.match(html,/<div class="settings-field" id="tinyAsrInstallField" hidden>/);
 const source=fs.readFileSync(path.join(__dirname,'../public/static/settings-window.js'),'utf8');
 const fn=source.slice(source.indexOf('function updateTranscriptionHint()'),source.indexOf('\nconst actions ='));
 const nodes=new Map();
 const getElementById=id=>{if(!nodes.has(id))nodes.set(id,{hidden:false,value:'',textContent:''});return nodes.get(id)};
 const mode=getElementById('transcriptionMode');
 const localAsr=getElementById('localAsr');
 const lang=getElementById('tinyAsrLanguage');
 const context=vm.createContext({document:{getElementById},transcriptionModeSelect:mode,LOCAL_TRANSCRIPTION_MODE:'local',connectionSettings:{openrouter_configured:true}});
 vm.runInContext(fn,context);
 function check(modeValue, modelValue, expectedLocal, expectedTiny){
   mode.value=modeValue;localAsr.value=modelValue;
   vm.runInContext('updateTranscriptionHint()',context);
   assert.equal(getElementById('localAsrField').hidden,!expectedLocal);
   assert.equal(getElementById('tinyAsrLanguageField').hidden,!expectedTiny);
   assert.equal(getElementById('tinyAsrInstallField').hidden,!expectedTiny);
 }
 check('local','gigaam',true,false);
 check('local','tinyasr',true,true);
 lang.value='uk';
 check('cloud','tinyasr',false,false);
 check('local','tinyasr',true,true);
 assert.equal(lang.value,'uk');
 check('local','gigaam',true,false);
});
