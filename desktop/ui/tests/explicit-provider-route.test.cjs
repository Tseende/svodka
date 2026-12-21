const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function fixture() {
    const mk = () => ({
        options: [], value: '', hidden: false, disabled: false,
        set innerHTML(_) { this.options = []; this.value = ''; },
        appendChild(x) { this.options.push(x); if (this.options.length===1 || x.selected) this.value=x.value; },
        prepend(x) { this.options.unshift(x); },
    });
    const controls = new Map();
    const document = { createElement: mk, getElementById(id) { if (!controls.has(id)) controls.set(id, mk()); return controls.get(id); } };
    const vmContext = vm.createContext({document, CLOUD_TRANSCRIPTION_MODE:"cloud", renderCustomSelectOptions() {}});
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
