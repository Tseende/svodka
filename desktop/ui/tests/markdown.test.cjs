const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const marked = require('../public/static/vendor/marked.umd.js');
const source = fs.readFileSync('public/static/modules/markdown.js', 'utf8');
const render = vm.runInNewContext(`${source}\nrenderMarkdown`, {
    window: { marked },
    document: { baseURI: 'http://tauri.localhost/' },
    URL,
});

test('allows web links and renders a rejected protocol as plain text', () => {
    assert.match(render('[ссылка](https://example.com/)'), /href="https:\/\/example\.com\/"/);
    assert.doesNotMatch(render('[ссылка](file:///example) ![изображение](data:,example)'), /<(?:a|img)\b/);
});

test('escapes raw HTML while preserving the original text in fenced code', () => {
    assert.match(render('<div>a & b</div>'), /&lt;div&gt;a &amp; b&lt;\/div&gt;/);
    assert.match(render('```html\n<div>a & b</div>\n```'), /<code[^>]*>&lt;div&gt;a &amp; b&lt;\/div&gt;/);
});
