const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const settings = fs.readFileSync('public/static/modules/settings.js','utf8');
const markup = fs.readFileSync('app/settings.html','utf8');
const sprite = fs.readFileSync('app/legacy.html','utf8').split('<!-- app-shell -->')[0];
const selects = fs.readFileSync('public/static/modules/selects.js','utf8');
const run = vm.createContext({document: {
    createElement(tag) {
        return {tag, classList:{toggle(){}}, setAttribute(k,v) {this[k]=v;}};
    },
}, appIcon: symbol => ({symbol})});
vm.runInContext(settings,run);
function icon(value,context) {
    return vm.runInContext(`modelIcon(${JSON.stringify(value)},${JSON.stringify(context)})`,run);
}
test('every settings sidebar icon resolves locally to a pinned Tabler sprite symbol', () => {
    const nav = markup.split('class="settings-nav"')[1].split('</nav>')[0];
    const ids = [...nav.matchAll(/<use href="#(settings-icon-[\w-]+)"/g)].map(m=>m[1]);
    assert.equal(new Set(ids).size,7);
    for (const id of ids) {
        assert.match(sprite,new RegExp('<symbol id="'+id+'" viewBox="0 0 24 24">'));
    }
    assert.match(fs.readFileSync('public/static/vendor/tabler/README.txt','utf8'), /61253b1946364dd4bb187b423eb43ff5b52ed8fd/);
});
test('exact providers, local speech publishers and MCP clients use real shipped marks, unknown models neutral geometry', () => {
    const cases = [
        ['openrouter','textProvider','openrouter'], ['deepseek','keyProvider','deepseek'],
        ['deepseek-flash','modelAnalysis','deepseek'], ['ollama','textProvider','ollama'],
        ['tinyasr','localAsr','telegram'], ['codex','mcpClient','codex-openai'],
        ['claude','mcpClient','claude-code'], ['hermes','mcpClient','nousresearch-hermes'],
        ['openai/whisper-large-v3','modelTranscription','openai'],
    ];
    for (const [value,context,brand] of cases) {
        const node=icon(value,context);
        assert.equal(node.src,`/static/vendor/thesvg/${brand}.svg`);
        assert.equal(node.alt,'');
        assert.equal(node['aria-hidden'],'true');
        assert.ok(fs.existsSync('public'+node.src));
    }
    for (const [value,context,symbol] of [
        ['','textProvider','settings-icon-ban'], ['gigaam','localAsr','settings-icon-waveform'],['openai/fake','ollamaModel','settings-icon-brain'],
        ['cloud','transcriptionMode','settings-icon-cloud'],['local','transcriptionMode','settings-icon-device-desktop'],
        ['unknown','mcpClient','settings-icon-robot'],['new/unspecified','modelAnalysis','i-sparkles'],
    ]) assert.equal(icon(value,context).symbol,symbol);
    assert.match(selects,/modelIcon\(selected.value, select.id\)/);
    assert.match(selects,/modelIcon\(option.value, select.id\)/);
    for (const id of ['localAsr','textProvider','mcpClient','ollamaModel']) assert.match(markup,new RegExp('<select id="'+id+'" data-model-select'));
});
test('brand SVG assets contain no active content or external references', () => {
    const dir='public/static/vendor/thesvg/';
    const source=fs.readFileSync(dir+'README.txt','utf8');
    for (const file of fs.readdirSync(dir).filter(x=>x.endsWith('.svg'))) {
        const svg=fs.readFileSync(dir+file,'utf8');
        assert.match(svg,/<svg\b/);
        assert.doesNotMatch(svg,/<(?:script|foreignObject|iframe|image|object|embed)\b|\bon[a-z]+\s*=|<!DOCTYPE|<!ENTITY/i);
        assert.doesNotMatch(svg,/\b(?:xlink:)?href\s*=\s*["'](?!#)/i);
        assert.doesNotMatch(svg,/url\(\s*['"]?(?!#)[^)]*\)/i);
        assert.ok(source.includes(file+' — public/icons/'),file);
    }
});
