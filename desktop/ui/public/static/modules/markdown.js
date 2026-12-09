function escapeMarkdownHtml(text) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

function safeMarkdownUrl(href, protocols) {
    try {
        const url = new URL(href, document.baseURI);
        return protocols.includes(url.protocol) ? url.href : null;
    } catch {
        return null;
    }
}

function renderMarkdown(text) {
    if (!text) return '';
    const source = String(text);
    try {
        const renderer = new window.marked.Renderer();
        renderer.html = ({ text }) => escapeMarkdownHtml(text);
        renderer.link = function (token) {
            const href = safeMarkdownUrl(token.href, ['http:', 'https:', 'mailto:']);
            return href === null ? this.parser.parseInline(token.tokens)
                : window.marked.Renderer.prototype.link.call(this, { ...token, href });
        };
        renderer.image = function (token) {
            const href = safeMarkdownUrl(token.href, ['http:', 'https:']);
            return href === null ? escapeMarkdownHtml(token.text)
                : window.marked.Renderer.prototype.image.call(this, { ...token, href });
        };
        return window.marked.parse(source, { breaks: true, gfm: true, renderer });
    } catch (e) {
        console.error('Markdown render failed:', e);
        return escapeMarkdownHtml(source).replace(/\n/g, '<br>');
    }
}

function renderMarkdownInto(el, text) {
    if (!el) return;
    el.innerHTML = renderMarkdown(text);
}
