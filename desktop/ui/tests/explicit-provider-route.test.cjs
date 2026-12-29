const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function fixture() {
    const mk = () => ({
        options: [], value: '', hidden: false, disabled: false,
        set innerHTML(_) { this.options = []; this.value = ''; },
        appendChild(x) { this.options.push(x); if (this.options.length===1 || x.selected) this.value=x.value; },
        replaceChildren(...options) { this.options = options; },
        prepend(x) { this.options.unshift(x); },
    });
    const controls = new Map();
    const document = { createElement: mk, getElementById(id) { if (!controls.has(id)) controls.set(id, mk()); return controls.get(id); } };
    const vmContext = vm.createContext({document, CLOUD_TRANSCRIPTION_MODE:"cloud", renderCustomSelectOptions() {},
        Option: function(text,value) { this.text = text; this.value = value; }});
    vm.runInContext(fs.readFileSync('public/static/modules/settings.js','utf8'),vmContext);
    const run = text => vm.runInContext(text,vmContext);
    return {get:id => document.getElementById(id),run};
}

test('migrated keys do not mean a recipient was chosen; report the stored model without enabling cloud', () => {
    const {get,run} = fixture();
    run("connectionSettings = {deepseek_configured:true,openrouter_configured:true,models_by_provider:{openrouter:['qwen/test'],deepseek:['deepseek-flash']}}; savedValues.set('modelAnalysis','qwen/test');savedValues.set('modelChat','qwen/test')");
    assert.equal(run('activeTextProvider(connectionSettings)'), '');
    run('syncRouteDraft()');
    assert.equal(get('modelAnalysis').value,'qwen/test');
    assert.equal(get('modelAnalysis').disabled,true);
    get('textProvider').value='deepseek';
    run('syncRouteDraft()');
    assert.equal(get('modelAnalysis').disabled,false);
    assert.equal(get('modelAnalysis').value,''); // an incompatible legacy model needs a new, explicit selection
    assert.deepEqual(get('modelAnalysis').options.map(o=>o.value),['','deepseek-flash']);
    get('textProvider').value='openrouter';
    run('syncRouteDraft()');
    assert.equal(get('modelAnalysis').value,'qwen/test');
    assert.equal(get('upstreamField').hidden,false);
});

test('routing is independent of which keys happen to be present or selected for editing', () => {
    const {run,get} = fixture();
    run("selectedKeyProvider='deepseek';connectionSettings={text_provider:'openrouter',openrouter_upstream:'one/turbo',analysis_model:'qwen/test',deepseek_configured:true,openrouter_configured:false,analysis_route:null}");
    assert.equal(run('activeTextProvider(connectionSettings)'),'openrouter');
    run('renderConnectionRouting()');
    assert.match(get('textProviderRoute').textContent,/OpenRouter.*one\/turbo.*маршрут не готов/);
    run("connectionSettings.text_provider='';renderConnectionRouting()");
    assert.match(get('textProviderRoute').textContent,/Текст не отправляется/);
});

test('Ollama shows a single model and only saves the local settings for text', () => {
    const {get,run} = fixture();
    run("connectionSettings = {text_provider:'ollama',analysis_model:'demo:8b',analysis_route:{revision:'r1'}}; for (const id of Object.values(settingsGroups.models.fields)) savedValues.set(id,'')");
    get('textProvider').value = 'ollama';
    get('ollamaUrl').value = 'http://localhost:11434';
    get('ollamaModel').value = 'demo:8b';
    get('openrouterUpstream').value = 'old';
    get('modelAnalysis').value = 'deepseek-flash';
    run('syncRouteDraft();renderConnectionRouting()');
    assert.equal(get('ollamaModelField').hidden,false);
    assert.equal(get('modelChatField').hidden,true);
    assert.equal(get('modelReasoningField').hidden,true);
    assert.match(get('textProviderRoute').textContent,/Ollama.*demo:8b/);
    assert.deepEqual({...run("settingChanges('models')")}, {
        text_provider:'ollama',ollama_url:'http://localhost:11434',ollama_model:'demo:8b'
    });
    get('textProvider').value = '';
    run('syncRouteDraft()');
    assert.equal(get('ollamaModelField').hidden,true);
    assert.deepEqual({...run("settingChanges('models')")}, {});
});

test('checking Ollama twice keeps a missing model visible and never selects a replacement', async () => {
    const {get,run} = fixture();
    get('textProvider').value = 'ollama';
    get('ollamaModel').value = 'saved:8b';
    get('ollamaUrl').value = 'http://localhost:11434';
    run(`
        for (const id of Object.values(settingsGroups.models.fields)) savedValues.set(id,document.getElementById(id).value);
        syncSettingsActions = () => {};
        setSettingsFeedback = () => {};
        const API_BASE_URL = '';
        const fetch = async () => ({ok:true, json:async () => ({models:['other:1b']})});
    `);
    for (let i=0; i<2; i++) {
        await run('checkOllama()');
        const picker = get('ollamaModel');
        assert.equal(picker.value, 'saved:8b');
        assert.equal(picker.options.find(o => o.value === picker.value).disabled, true);
        assert.equal(run("verifiedOllamaModels.has('saved:8b')"), false);
        assert.equal(run("verifiedOllamaModels.has('other:1b')"), true);
        assert.deepEqual({...run("settingChanges('models')")}, {});
    }
});
test('a provider model list without a saved choice never silently selects its first model',()=>{
 const {run,get}=fixture();
 run("fillModelSelect(document.getElementById('modelAnalysis'),['first','second'],'')");
 assert.equal(get('modelAnalysis').value,'');
 assert.deepEqual(get('modelAnalysis').options.map(o=>o.value),['','first','second']);
});
