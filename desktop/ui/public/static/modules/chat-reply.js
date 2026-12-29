// Adapted from DesignBookmark's Streaming reply using OpenSpeek's spring engine.
const CHAT_WORD_INTERVAL_MS = 70;
const CHAT_REVEAL_BUDGET_MS = 2600;
const chatReducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

function chatSpring(value, target, stiffness, damping, precision = 0.002) {
    return { value, target, stiffness, damping, precision, velocity: 0 };
}

function chatOpacity(value) {
    return Math.max(0, Math.min(1, value));
}

function animateChatEntrance(message, isQuestion = false) {
    if (chatReducedMotion.matches) return;
    const spring = chatSpring(0, 1, 300, 22);
    let last = performance.now();

    function draw(now) {
        const settled = advanceSpring(spring, Math.max(0, Math.min((now - last) / 1000, 1 / 30)));
        last = now;
        if (settled || !message.isConnected || chatReducedMotion.matches) {
            message.style.removeProperty('opacity');
            message.style.removeProperty('transform');
            return;
        }
        message.style.opacity = chatOpacity(spring.value);
        const scale = isQuestion ? 0.92 + 0.08 * spring.value : 1;
        message.style.transform = `translateY(${14 * (1 - spring.value)}px) scale(${scale})`;
        requestAnimationFrame(draw);
    }

    message.style.opacity = '0';
    requestAnimationFrame(draw);
}

function showChatThinking(text = 'Думаю…') {
    const message = feedNode('div', 'msg chat-reply');
    const bubble = feedNode('div', 'chat-reply-bubble');
    bubble.appendChild(feedNode('span', 'chat-reply-thinking', text));
    message.appendChild(bubble);
    feedAppend(message);
    animateChatEntrance(message);
    return message;
}

// Link only explicit timestamps that exist in the source, without modifying
// the provider text used for copy/export or turning arbitrary numbers into links.
function linkTranscriptTimes(content) {
    if (!feedHasTranscription || !currentTranscription) return;
    const valid = new Set(Array.from(currentTranscription.matchAll(/^\[(\d{2,}:[0-5]\d:[0-5]\d)\]/gm), m => m[1]));
    if (!valid.size) return;
    const walker = document.createTreeWalker(content.querySelector('.analysis-text'), NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (walker.nextNode()) {
        if (!walker.currentNode.parentElement.closest('a,code,pre,button')) nodes.push(walker.currentNode);
    }
    for (const node of nodes) {
        const text = node.data;
        let offset = 0;
        const fragment = document.createDocumentFragment();
        for (const match of text.matchAll(/\b(?:\d{2,}:)?[0-5]\d:[0-5]\d\b/g)) {
            const stamp = match[0].length === 5 ? '00:' + match[0] : match[0];
            if (!valid.has(stamp)) continue;
            const button = feedNode('button', 'turn-link', match[0]);
            button.type = 'button';
            button.title = 'Перейти к реплике';
            button.onclick = async () => {
                selectResultView('transcript');
                const message = feedVariantEls.transcription;
                await message?.reviewReady;
                if (!message?.isConnected || feedEl.dataset.view !== 'transcript') return;
                const wrap = message.querySelector('.transcription-wrap');
                if (wrap.querySelector('[data-timed="true"]')) wrap.querySelector('.transcription-view-toggle')?.click();
                const target = wrap.querySelector(`[data-timestamp="${stamp}"]`);
                if (!target) return;
                wrap.querySelector('.transcription-text').classList.remove('is-collapsed');
                target.scrollIntoView({ block: 'center', behavior: chatReducedMotion.matches ? 'instant' : 'smooth' });
                target.classList.add('is-hit');
                setTimeout(() => target.classList.remove('is-hit'), 1800);
            };
            fragment.append(text.slice(offset, match.index), button);
            offset = match.index + match[0].length;
        }
        if (offset) node.replaceWith(fragment, text.slice(offset));
    }
}

function showChatReply(options, { pending, fullWidth = false, animate = false } = {}) {
    const content = buildFeedBot(options);
    content.classList.add('chat-reply-content');
    if (!fullWidth) linkTranscriptTimes(content);
    if (options.linkSources) transcriptReview.link(content);
    const reveal = !chatReducedMotion.matches && Boolean(options.markdown?.trim());
    if (!pending && animate && reveal) pending = showChatThinking(options.label);
    if (!pending) {
        const message = feedNode('div', 'msg chat-reply');
        if (fullWidth) message.classList.add('chat-reply-wide');
        const bubble = feedNode('div', 'chat-reply-bubble');
        bubble.appendChild(content);
        message.appendChild(bubble);
        return feedAppend(message);
    }

    if (fullWidth) pending.classList.add('chat-reply-wide');
    const bubble = pending.firstElementChild;
    const thinking = bubble.firstElementChild;
    if (!reveal) {
        bubble.replaceChildren(content);
        return pending;
    }

    const width = chatSpring(bubble.offsetWidth, pending.clientWidth, 260, 26, 0.15);
    const height = chatSpring(bubble.offsetHeight, bubble.offsetHeight, 260, 26, 0.15);
    const fade = chatSpring(1, 0, 300, 30);
    const body = content.querySelector('.analysis-text');
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
    const textNodes = [];
    while (walker.nextNode()) textNodes.push(walker.currentNode);
    const words = textNodes.flatMap(node => {
        if (!node.textContent.trim()) return [];
        const fragment = document.createDocumentFragment();
        const replacements = node.textContent.split(/(\S+)/).map((part, index) => {
            if (!(index % 2)) {
                fragment.append(part);
                return null;
            }
            const word = feedNode('span', 'chat-reply-word', part);
            fragment.appendChild(word);
            return { element: word, spring: chatSpring(0, 1, 340, 26) };
        });
        node.replaceWith(fragment);
        return replacements.filter(Boolean);
    });
    if (!words.length) {
        bubble.replaceChildren(content);
        return pending;
    }

    bubble.setAttribute('aria-busy', 'true');
    bubble.classList.add('is-revealing');
    bubble.style.width = `${width.value}px`;
    bubble.style.height = `${height.value}px`;
    content.style.width = `${width.target}px`;
    content.inert = true;
    bubble.appendChild(content);
    thinking.setAttribute('aria-hidden', 'true');
    const bottomPadding = parseFloat(getComputedStyle(content).paddingBottom);

    const interval = Math.min(CHAT_WORD_INTERVAL_MS, CHAT_REVEAL_BUDGET_MS / words.length);
    const started = performance.now();
    let last = started;
    let revealed = 0;
    let active = [];

    function finish() {
        for (const { element } of words) element.replaceWith(element.textContent);
        body.normalize();
        content.inert = false;
        content.style.removeProperty('width');
        thinking.remove();
        bubble.classList.remove('is-revealing');
        bubble.style.removeProperty('width');
        bubble.style.removeProperty('height');
        bubble.removeAttribute('aria-busy');
    }

    function draw(now) {
        if (!pending.isConnected || chatReducedMotion.matches) {
            finish();
            return;
        }
        const dt = Math.max(0, Math.min((now - last) / 1000, 1 / 30));
        last = now;
        const visibleCount = Math.min(words.length, 1 + Math.floor((now - started) / interval));
        const fullWidth = pending.clientWidth;
        const follow = feedEl && feedEl.scrollHeight - feedEl.clientHeight - feedEl.scrollTop < 24;
        if (visibleCount !== revealed || fullWidth !== width.target) {
            width.target = fullWidth;
            content.style.width = `${fullWidth}px`;
            const word = words[visibleCount - 1].element;
            const bottom = word.getBoundingClientRect().bottom - content.getBoundingClientRect().top;
            height.target = visibleCount === words.length ? content.offsetHeight : bottom + bottomPadding;
            active.push(...words.slice(revealed, visibleCount));
            revealed = visibleCount;
        }
        const widthDone = advanceSpring(width, dt);
        const heightDone = advanceSpring(height, dt);
        const fadeDone = advanceSpring(fade, dt);
        active = active.filter(({ element, spring }) => {
            const settled = advanceSpring(spring, dt);
            const opacity = chatOpacity(spring.value);
            element.style.opacity = opacity;
            element.style.transform = `translateY(${6 * (1 - spring.value)}px)`;
            element.style.filter = opacity < 0.98 ? `blur(${4 * (1 - opacity)}px)` : 'none';
            return !settled;
        });
        bubble.style.width = `${width.value}px`;
        bubble.style.height = `${height.value}px`;
        thinking.style.opacity = chatOpacity(fade.value);
        if (follow && feedEl.scrollTop < pending.offsetTop - 12) {
            feedEl.scrollTop = Math.min(feedEl.scrollHeight - feedEl.clientHeight, pending.offsetTop - 12);
        }
        if (revealed === words.length && !active.length && widthDone && heightDone && fadeDone) {
            finish();
        } else {
            requestAnimationFrame(draw);
        }
    }

    requestAnimationFrame(draw);
    return pending;
}
