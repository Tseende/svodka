// ===== markdown.js — рендер markdown-ответов модели в красивый HTML =====
// Обёртка над marked: экранирует сырой HTML (безопасность), затем рендерит markdown.

function renderMarkdown(text) {
    if (!text) return '';
    // Only '&' and '<' need escaping to neutralise raw HTML; keeping '>' lets
    // markdown blockquotes ("> текст") render instead of showing a literal '>'.
    const safe = String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;');
    try {
        return window.marked.parse(safe, { breaks: true, gfm: true });
    } catch (e) {
        console.error('Markdown render failed:', e);
        return safe.replace(/\n/g, '<br>');
    }
}

function renderMarkdownInto(el, text) {
    if (!el) return;
    el.innerHTML = renderMarkdown(text);
}
