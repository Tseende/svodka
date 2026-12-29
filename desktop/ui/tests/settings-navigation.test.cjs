const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const html = fs.readFileSync('app/settings.html', 'utf8');
const js = fs.readFileSync('public/static/modules/settings.js', 'utf8');

test('settings start at recording; exactly one category and one panel are active', () => {
    const nav = [...html.matchAll(/<button[^>]+data-settings-panel="([^"]+)"[^>]*>/g)];
    const panels = [...html.matchAll(/<section class="settings-panel" id="([^"]+)"[^>]*>/g)];
    assert.equal(nav.length, 6);
    assert.deepEqual(nav.filter(x => x[0].includes('aria-current="true"')).map(x => x[1]), ['settings-capture']);
    assert.deepEqual(panels.filter(x => !x[0].includes(' hidden')).map(x => x[1]), ['settings-capture']);
});
test('local processing mode is independent of the chosen model; default and draft cannot disagree', () => {
    assert.match(html, /<option value="local" selected>На компьютере<\/option>/);
    assert.doesNotMatch(js, /localOption\.textContent/);
});
test('following a shortcut reveals every enclosing disclosure without changing fields', () => {
    const outer = {open:false,parentElement:null}, inner={open:false,parentElement:{closest:()=>outer}};
    const target={value:'draft',parentElement:{closest:()=>inner}};
    vm.runInNewContext(js.slice(js.indexOf('function revealSettingsTarget'), js.indexOf('function initSettingsWorkspace'))+';revealSettingsTarget(target)',{target});
    assert.equal(outer.open,true);
    assert.equal(inner.open,true);
    assert.equal(target.value,'draft');
});
test('connection disclosure badges track pending edits and disappear after a revert without touching the model draft', () => {
    const nodes = new Map(), dirty = new Map();
    function node(id) {
        if (!nodes.has(id)) nodes.set(id, {id,value:'',hidden:false,attrs:new Set(),toggleAttribute(key, value) { if (value) this.attrs.add(key); else this.attrs.delete(key); }});
        return nodes.get(id);
    }
    const document = {getElementById:node};
    const context = vm.createContext({document});
    vm.runInContext(js,context);
    vm.runInContext('setSettingsDirty=(group,changed)=>dirty.set(group,changed);',Object.assign(context,{dirty}));
    vm.runInContext("connectionSettings={}; savedValues.set('modelChat','model A');",context);
    const model = node('modelChat'), disclosure=node('modelOptions');
    node('textProvider').value='openrouter'; model.value='model B';
    node('providerWhisper').hidden = node('providerCleanup').hidden = true;
    vm.runInContext('syncSettingsActions()',context);
    assert.equal(disclosure.open,undefined);
    assert.equal(disclosure.attrs.has('data-pending'),true);
    assert.equal(model.value,'model B');
    assert.equal(node('processingOptions').hidden,true);
    assert.equal(dirty.get('connection'),true);
    model.value='model A';
    node('providerCleanup').hidden=false;
    vm.runInContext('syncSettingsActions()',context);
    assert.equal(disclosure.attrs.size,0);
    assert.equal(node('processingOptions').hidden,false);
    assert.equal(dirty.get('connection'),false);
});
