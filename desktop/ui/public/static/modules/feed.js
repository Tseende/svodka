// ===== feed — правая панель как чат: прогресс, отчёт, доп. материалы по кнопкам, вопросы =====

const feedEl = document.getElementById('resultFeed');

(function initFeedEdgeFade() {
    if (!feedEl) return;
    const fadeDepth = 12;
    let frame = 0;
    let previousTop = 0;
    let previousBottom = 0;

    function schedule() {
        if (frame) return;
        frame = requestAnimationFrame(() => {
            frame = 0;
            const maxScroll = Math.max(0, feedEl.scrollHeight - feedEl.clientHeight);
            const scrollTop = Math.max(0, Math.min(maxScroll, feedEl.scrollTop));
            const top = Math.min(fadeDepth, scrollTop);
            const bottom = Math.min(fadeDepth, maxScroll - scrollTop);
            if (top !== previousTop) feedEl.style.setProperty('--feed-fade-top', `${top}px`);
            if (bottom !== previousBottom) feedEl.style.setProperty('--feed-fade-bottom', `${bottom}px`);
            previousTop = top;
            previousBottom = bottom;
        });
    }

    // Messages can grow after insertion while a reply is being revealed.
    const resize = new ResizeObserver(schedule);
    resize.observe(feedEl);
    for (const message of feedEl.children) resize.observe(message);
    new MutationObserver(records => {
        for (const { removedNodes, addedNodes } of records) {
            for (const node of removedNodes) if (node instanceof Element) resize.unobserve(node);
            for (const node of addedNodes) if (node instanceof Element) resize.observe(node);
        }
        schedule();
    }).observe(feedEl, { childList: true });
    feedEl.addEventListener('scroll', schedule, { passive: true });
})();

document.addEventListener('pointerdown', event => {
    for (const picker of document.querySelectorAll('.msg-download-picker[open]')) {
        if (!picker.contains(event.target)) picker.open = false;
    }
});

const FEED_VARIANTS = {
    summary: { label: 'Сводка', icon: 'i-text' },
    deep_dive: { label: 'Глубокий разбор', icon: 'i-sparkles' },
    transcription: { label: 'Расшифровка', icon: 'i-file-audio' },
    stats: { label: 'Разговор', icon: 'i-adjustments' },
};

let feedChipsEl = null;
let feedProgressRun = null;
let feedProgressCounter = 0;
let feedHasTranscription = false;
let feedStats = null;
let feedTranscriptionMeta = '';
let feedExportSource = null;
let feedSubtitleTiming = 'unavailable';
let feedVariantEls = {};
const feedVariantPending = new Set();

function feedNode(tag, className, text) {
    const el = document.createElement(tag);
    if (className) el.className = className;
    if (text != null) el.textContent = text;
    return el;
}

// Прокручиваем к концу ленты, но не так, чтобы начало длинного сообщения ушло вверх.
function feedReveal(node) {
    if (!feedEl) return;
    requestAnimationFrame(() => {
        if (!node.isConnected || !node.getClientRects().length) return;
        if (feedEl.dataset.view === 'report' && node.matches('.msg-user, .chat-reply-wide')
            && feedEl.querySelector('.review-notice')) return;
        const end = feedEl.scrollHeight - feedEl.clientHeight;
        const top = Math.max(0, node.offsetTop - 12);
        feedEl.scrollTo({ top: Math.min(end, top), behavior: 'smooth' });
    });
}

function feedAppend(node, { reveal = true } = {}) {
    if (!feedEl) return node;
    if (feedChipsEl && feedChipsEl.parentNode === feedEl) {
        feedEl.insertBefore(node, feedChipsEl);
    } else {
        feedEl.appendChild(node);
    }
    if (reveal) feedReveal(node);
    return node;
}

const resultTabs = document.querySelector('.result-tabs');
const resultTab = view => resultTabs.querySelector(`[data-view="${view}"]`);

function selectResultView(view) {
    if (resultTabs.hidden || resultTab(view).hidden) return;
    feedEl.dataset.view = view;
    for (const button of resultTabs.children) {
        button.setAttribute('aria-pressed', String(button.dataset.view === view));
    }
    if (view === 'transcript' && !feedVariantEls.transcription?.isConnected) feedShowTranscription();
    feedEl.scrollTop = view === 'chat' ? feedEl.scrollHeight : 0;
}

resultTabs.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button) selectResultView(button.dataset.view);
});

function selectStandaloneTranscriptView() {
    resultTabs.hidden = false;
    resultTab('transcript').hidden = false;
    resultTab('report').hidden = true;
    resultTab('chat').hidden = true;
    selectResultView('transcript');
}

function feedReset() {
    meetingPlayer.reset();
    resultTabs.hidden = true;
    delete feedEl.dataset.view;
    // Draft clearing belongs to workspace transitions (feedStart, clearAll,
    // a different meeting), not a rerender of the same saved result.
    if (feedEl) feedEl.textContent = '';
    feedChipsEl = null;
    clearInterval(feedProgressRun?.timer);
    feedProgressRun = null;
    feedHasTranscription = false;
    feedStats = null;
    feedTranscriptionMeta = '';
    feedExportSource = null;
    feedSubtitleTiming = 'unavailable';
    feedVariantEls = {};
    feedVariantPending.clear();
}

function resetVariants() {
    feedVariantEls = {};
}

function feedUser(text, sub) {
    const message = feedNode('div', 'msg msg-user');
    message.appendChild(feedNode('div', 'msg-text', text));
    if (sub) message.appendChild(feedNode('div', 'msg-sub', sub));
    return feedAppend(message);
}

function feedCopy(text, button) {
    const done = () => {
        const use = button.querySelector('use');
        if (!use) return;
        use.setAttribute('href', '#i-check');
        setTimeout(() => use.setAttribute('href', '#i-copy'), 1200);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(done).catch(() => {});
        return;
    }
    const area = document.createElement('textarea');
    area.value = text;
    area.style.cssText = 'position:fixed;opacity:0';
    document.body.appendChild(area);
    area.select();
    document.execCommand('copy');
    document.body.removeChild(area);
    done();
}

function feedTools(copyText, download) {
    const tools = feedNode('div', 'msg-tools');
    const button = feedNode('button', 'icon-button icon-button-small msg-tool');
    button.type = 'button';
    button.title = 'Копировать';
    button.setAttribute('aria-label', 'Копировать');
    button.appendChild(appIcon('i-copy'));
    button.addEventListener('click', () => {
        feedCopy(typeof copyText === 'function' ? copyText() : copyText, button);
    });
    tools.appendChild(button);
    if (download && window.__openSpeekInvoke) tools.appendChild(feedDownload(download));
    return tools;
}

function feedDownload({ formats, save, note = '' }) {
    const wrap = feedNode('div', 'msg-download');
    const picker = feedNode('details', 'msg-download-picker');
    const trigger = feedNode('summary', 'icon-button icon-button-small msg-tool');
    trigger.title = 'Скачать';
    trigger.setAttribute('aria-label', 'Скачать');
    trigger.appendChild(appIcon('i-download'));
    const choices = feedNode('div', 'msg-download-options');
    const status = feedNode('span', 'msg-download-status', note);
    status.setAttribute('role', 'status');
    let saving = false;
    for (const format of formats) {
        const name = format.toUpperCase();
        const option = feedNode('button', 'btn btn-quiet btn-small', name);
        option.type = 'button';
        option.setAttribute('aria-label', `Скачать в формате ${name}`);
        option.addEventListener('click', async () => {
            if (saving) return;
            saving = true;
            picker.open = false;
            trigger.focus();
            status.textContent = 'Сохранение…';
            try {
                status.textContent = await save(format) ? `Файл ${name} сохранён` : note;
            } catch (error) {
                status.textContent = `Не удалось сохранить файл. ${error.message || error}`;
            } finally {
                saving = false;
            }
        });
        choices.append(option);
    }
    picker.append(trigger, choices);
    picker.addEventListener('keydown', event => {
        if (event.key !== 'Escape' || !picker.open) return;
        event.preventDefault();
        picker.open = false;
        trigger.focus();
    });
    picker.addEventListener('focusout', event => {
        if (event.relatedTarget && !picker.contains(event.relatedTarget)) picker.open = false;
    });
    wrap.append(picker, status);
    return wrap;
}

function buildFeedBot({ label, model, markdown, node, copyText, download, reportTitle }) {
    const message = feedNode('div', 'msg msg-bot');
    const head = feedNode('div', 'msg-heading');
    const title = feedNode('div', 'msg-label');
    title.appendChild(feedNode('span', 'msg-label-name', label));
    if (model) title.appendChild(feedNode('span', 'msg-label-model', model));
    head.appendChild(title);
    message.appendChild(head);
    let body = node;
    if (!body) {
        body = feedNode('div', 'analysis-text');
        renderMarkdownInto(body, markdown);
    }
    message.appendChild(body);
    if (reportTitle) {
        download = {
            formats: ['md', 'txt'],
            save: format => window.__openSpeekInvoke('export_report', {
                title: reportTitle(),
                format,
                content: format === 'md' ? markdown : body.innerText,
            }),
        };
    }
    if (copyText) message.appendChild(feedTools(copyText, download));
    return message;
}

function feedBot(options) {
    return feedAppend(buildFeedBot(options));
}

function feedNote(text, kind) {
    const note = feedNode('div', 'feed-note' + (kind === 'error' ? ' is-error' : ''), text);
    if (kind === 'error') note.setAttribute('role', 'alert');
    return feedAppend(note);
}

function feedThinking(text) {
    const message = feedNode('div', 'msg msg-bot is-thinking');
    message.appendChild(feedNode('span', 'feed-spinner'));
    message.appendChild(feedNode('span', null, text));
    return feedAppend(message);
}

// Agent steps motion adapted from Kokonut UI's AI State Loading (MIT).
function feedProgressStart(definitions, firstStep) {
    const card = feedNode('section', 'agent-steps');
    const header = feedNode('button', 'agent-steps-header');
    header.type = 'button';
    const title = feedNode('output', 'agent-steps-title');
    const elapsed = feedNode('span', 'agent-steps-time');
    elapsed.setAttribute('aria-hidden', 'true');
    const chevron = appIcon('i-chevron-down');
    header.append(title, elapsed, chevron);
    const panel = feedNode('div', 'agent-steps-panel');
    panel.id = `agent-steps-${++feedProgressCounter}`;
    const list = feedNode('ol', 'agent-steps-list');
    list.setAttribute('role', 'list');
    panel.append(list);
    card.append(header, panel);
    header.setAttribute('aria-controls', panel.id);
    function expand(open) {
        header.setAttribute('aria-expanded', String(open));
        panel.inert = !open;
    }
    header.addEventListener('click', () => expand(panel.inert));
    expand(true);

    const steps = new Map(definitions.map(([id, label, optional]) => {
        const row = feedNode('li', 'agent-step');
        row.hidden = Boolean(optional);
        const icon = feedNode('span', 'agent-step-icon');
        icon.setAttribute('aria-hidden', 'true');
        const content = feedNode('div', 'agent-step-content');
        const name = feedNode('span', 'agent-step-label');
        const detail = feedNode('p', 'agent-step-detail');
        detail.hidden = true;
        content.append(name, detail);
        const duration = feedNode('span', 'agent-step-duration');
        duration.hidden = true;
        row.append(icon, content, duration);
        list.append(row);
        return [id, { row, icon, name, detail, duration, label, status: null, started: null }];
    }));
    const started = Date.now();
    const tick = () => {
        const time = Math.max(0, Math.floor((Date.now() - started) / 1000));
        const minutes = Math.floor(time / 60);
        const seconds = time % 60;
        const text = minutes ? `${minutes} мин ${String(seconds).padStart(2, '0')} с` : `${seconds} с`;
        if (elapsed.textContent !== text) elapsed.textContent = text;
    };
    clearInterval(feedProgressRun?.timer);
    feedProgressRun = { card, steps, title, tick, expand, timer: setInterval(tick, 500) };
    feedProgressUpdate(Object.fromEntries(definitions.map(([id, , optional]) =>
        [id, id === firstStep ? 'running' : optional ? 'hidden' : 'pending'])));
    tick();
    feedAppend(card);
}

function feedProgressUpdate(changes, detail) {
    const run = feedProgressRun;
    if (!run) return;
    for (const [id, status] of Object.entries(changes)) {
        const step = run.steps.get(id);
        if (!step || step.status === status) continue;
        if (status === 'running') {
            step.started = performance.now();
            step.duration.hidden = true;
        } else if (step.status === 'running' && (status === 'done' || status === 'error')) {
            const seconds = (performance.now() - step.started) / 1000;
            step.duration.textContent = `${seconds.toLocaleString('ru-RU', {
                maximumFractionDigits: seconds < 10 ? 1 : 0,
            })} с`;
            step.duration.hidden = false;
        }
        step.status = status;
        step.row.dataset.status = status;
        step.row.hidden = status === 'hidden';
        step.icon.replaceChildren();
        const statusText = { pending: 'Ожидает', running: 'В работе', done: 'Готово', error: 'Ошибка' }[status];
        if (statusText) step.name.replaceChildren(feedNode('span', 'visually-hidden', `${statusText}. `));
        if (status === 'running') {
            step.icon.appendChild(feedNode('span', 'feed-spinner'));
            const wave = feedNode('span', 'agent-step-wave');
            wave.setAttribute('aria-hidden', 'true');
            Array.from(step.label).forEach((letter, index) => {
                const span = feedNode('span', null, letter);
                span.style.animationDelay = `${index * 0.05}s`;
                wave.appendChild(span);
            });
            step.name.append(feedNode('span', 'visually-hidden', step.label), wave);
        } else {
            step.name.append(document.createTextNode(step.label));
            if (status === 'done' || status === 'error') {
                step.icon.appendChild(appIcon(status === 'done' ? 'i-check' : 'i-x'));
            }
        }
        if (status !== 'running') step.detail.hidden = true;
    }
    if (detail) {
        const step = run.steps.get(detail.id);
        if (step?.status === 'running' && step.detail.textContent !== detail.text) {
            step.detail.textContent = detail.text;
            step.detail.hidden = !detail.text;
        }
    }
    let running;
    for (const step of run.steps.values()) {
        if (!running && step.status === 'running') {
            running = step;
            step.row.setAttribute('aria-current', 'step');
        } else {
            step.row.removeAttribute('aria-current');
        }
    }
    if (running && run.title.textContent !== running.label) run.title.textContent = running.label;
}

function feedProgressStep(id, text = '') {
    const transitions = {};
    for (const [key, step] of feedProgressRun?.steps || []) {
        if (step.status === 'running' && key !== id) transitions[key] = 'done';
    }
    feedProgressUpdate({ ...transitions, [id]: 'running' }, { id, text });
}

function feedProgressDone(summary, failed = false) {
    const run = feedProgressRun;
    if (!run) return;
    const final = {};
    for (const [id, step] of run.steps) {
        if (step.status === 'running') final[id] = failed ? 'error' : 'done';
        if (step.status === 'pending') final[id] = 'hidden';
    }
    feedProgressUpdate(final);
    clearInterval(run.timer);
    run.tick();
    run.title.textContent = summary;
    if (!failed) run.expand(false);
    feedProgressRun = null;
}

function feedFlash(node) {
    if (!feedEl) return;
    feedEl.scrollTo({ top: Math.max(0, node.offsetTop - 12), behavior: 'smooth' });
    node.classList.remove('is-flash');
    void node.offsetWidth;
    node.classList.add('is-flash');
    setTimeout(() => node.classList.remove('is-flash'), 1400);
}

// ── Кнопки-подсказки под последним сообщением ────────────────────────────────
function feedShowChips({ reveal = true, stale = false } = {}) {
    if (!feedEl) return;
    if (feedChipsEl) feedChipsEl.remove();
    const wrap = feedNode('div', 'feed-chips');
    const kinds = stale ? [] : ['summary', 'deep_dive'];

    if (feedStats?.available || (feedStats === null && feedSubtitleTiming === 'exact')) kinds.push('stats');
    kinds.forEach((kind) => {
        const chip = feedNode('button', 'feed-chip');
        chip.type = 'button';
        chip.dataset.kind = kind;
        chip.appendChild(appIcon(FEED_VARIANTS[kind].icon));
        chip.appendChild(feedNode('span', null, FEED_VARIANTS[kind].label));
        chip.classList.toggle('is-used', Boolean(feedVariantEls[kind]));
        chip.addEventListener('click', () => feedOpenVariant(kind));
        wrap.appendChild(chip);
    });
    feedChipsEl = wrap;
    feedEl.appendChild(wrap);
    setVariantActionsEnabled(Boolean(currentAnalysisId));
    if (reveal) feedReveal(wrap);
}

function setVariantActionsEnabled(enabled) {
    if (!feedChipsEl) return;
    feedChipsEl.querySelectorAll('.feed-chip').forEach((chip) => {
        const kind = chip.dataset.kind;
        chip.disabled = !enabled && kind !== 'transcription' && !(kind === 'stats' && feedStats?.available) && !feedVariantEls[kind];
    });
}

function feedMarkChip(kind, busy) {
    const chip = feedChipsEl?.querySelector(`.feed-chip[data-kind="${kind}"]`);
    if (!chip) return;
    chip.classList.toggle('is-busy', Boolean(busy));
    chip.classList.toggle('is-used', Boolean(feedVariantEls[kind]));
}

function renderTranscription(body, text) {
    const turns = [...text.matchAll(/^\[(\d{2,}:[0-5]\d:[0-5]\d)\][ \t]+(?:(Участник \d+|Собеседник \d+|Микрофон|Системный звук|Говорящий не определ[её]н):[ \t]*)?/gm)];
    if (!turns.length) {
        renderMarkdownInto(body, text);
        return;
    }

    const introduction = text.slice(0, turns[0].index).trim();
    if (introduction) body.appendChild(feedNode('p', 'transcription-speech', introduction));

    const list = feedNode('ol', 'transcription-turns');
    list.setAttribute('role', 'list');
    turns.forEach(([prefix, timestamp, speaker], index) => {
        const start = turns[index].index + prefix.length;
        const speech = text.slice(start, turns[index + 1]?.index).trim();
        list.appendChild(transcriptionTurn(timestamp, speaker, speech));
    });
    body.appendChild(list);
}

function transcriptionTurn(timestamp, speaker, speech) {
    const turn = feedNode('li', 'transcription-turn');
    const heading = feedNode('div', 'transcription-turn-heading');
    const time = feedNode(meetingPlayer.available ? 'button' : 'span', 'transcription-time', timestamp);
    if (meetingPlayer.available) {
        time.type = 'button';
        time.title = 'Воспроизвести с этой реплики';
        time.onclick = () => meetingPlayer.seek(timestamp);
    }
    heading.appendChild(time);
    turn.dataset.timestamp = timestamp;
    if (speaker) {
        const number = speaker.match(/\d+$/)?.[0];
        const badge = feedNode('span', 'speaker-badge', number || speaker[0]);
        badge.setAttribute('aria-hidden', 'true');
        turn.dataset.tone = number ? String((Number(number) + (speaker.startsWith('Собеседник') ? 0 : 3)) % 4)
            : speaker === 'Микрофон' ? '0' : speaker === 'Системный звук' ? '1' : 'neutral';
        heading.append(badge, feedNode('strong', 'transcription-speaker', speaker));
    }
    turn.append(heading, feedNode('p', 'transcription-speech', speech));
    return turn;
}

function feedShowTimedTranscript(body, segments) {
    const wrap = body.closest('.transcription-wrap');
    let view = wrap.querySelector('.transcription-view-toggle');
    if (!view) {
        view = feedNode('button', 'btn btn-quiet btn-small transcription-view-toggle');
        view.type = 'button';
        view.setAttribute('aria-controls', body.id);
        view.addEventListener('click', () => {
            if (body.dataset.timed === 'true') {
                body.replaceChildren();
                renderTranscription(body, currentTranscription);
                delete body.dataset.timed;
                view.textContent = 'Реплики с таймкодами';
            } else {
                feedShowTimedTranscript(body, segments);
            }
        });
        body.before(view);
    }
    if (body.dataset.timed === 'true') return;
    view.textContent = 'Сплошной текст';
    body.dataset.timed = 'true';
    const list = feedNode('ol', 'transcription-turns');
    list.setAttribute('role', 'list');
    for (const [index, segment] of segments) {
        const speaker = segment.speaker || (segment.channel === 0 ? 'Микрофон' : segment.channel === 1 ? 'Системный звук' : '');
        const turn = transcriptionTurn(formatHitTime(segment.start_ms), speaker, segment.text);
        transcriptReview.decorate(turn, index, segment, speaker);
        turn.dataset.segmentIndex = index;
        turn.tabIndex = -1;
        list.appendChild(turn);
    }
    body.replaceChildren(list);
}

let feedTranscriptSequence = 0;

function feedShowTranscription(label = 'Расшифровка') {
    if (!currentTranscription) {
        feedNote('Расшифровки нет: анализ выполнен по тексту.');
        return;
    }
    const wrap = feedNode('div', 'transcription-wrap');
    const body = feedNode('div', 'analysis-text transcription-text is-collapsed');
    body.id = `feedTranscriptText-${++feedTranscriptSequence}`;
    renderTranscription(body, currentTranscription);
    const toggle = feedNode('button', 'msg-more', 'Развернуть');
    toggle.type = 'button';
    toggle.hidden = true;
    toggle.setAttribute('aria-controls', body.id);
    toggle.setAttribute('aria-expanded', 'false');
    toggle.addEventListener('click', () => {
        const wasAboveViewport = wrap.getBoundingClientRect().top < feedEl.getBoundingClientRect().top;
        const collapsed = body.classList.toggle('is-collapsed');
        toggle.textContent = collapsed ? 'Развернуть' : 'Свернуть';
        toggle.setAttribute('aria-expanded', String(!collapsed));
        if (collapsed && wasAboveViewport) feedReveal(message);
    });
    wrap.append(body, toggle);
    const source = feedExportSource;
    const download = source && {
        formats: feedSubtitleTiming === 'unavailable' ? ['md', 'txt'] : ['srt', 'vtt', 'md', 'txt'],
        note: feedSubtitleTiming === 'approximate' ? 'Таймкоды приблизительные' : '',
        save: format => window.__openSpeekInvoke('export_transcription', { source, format }),
    };
    const message = feedAppend(buildFeedBot({
        label,
        model: feedTranscriptionMeta,
        node: wrap,
        copyText: currentTranscription,
        download,
    }), { reveal: false });
    message.classList.add('transcript-message');
    if (label === 'Расшифровка') message.classList.add('default-transcript');
    feedVariantEls.transcription = message;
    feedMarkChip('transcription', false);
    message.reviewReady = transcriptReview.enable(body,feedSubtitleTiming);
    requestAnimationFrame(() => {
        // 0 = the panel is not on screen right now (another view is open): keep the toggle.
        toggle.hidden = body.scrollHeight > 0 && body.scrollHeight <= body.clientHeight + 2;
        if (toggle.hidden) body.classList.remove('is-collapsed');
    });
    return message;
}

// ── Статистика разговора: структура, а не оценка участников ──────────────────
function formatDuration(ms) {
    if (ms > 0 && ms < 1000) return 'меньше 1 с';
    const total = Math.max(0, Math.round(Number(ms) / 1000));
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    return minutes ? `${minutes} мин ${String(seconds).padStart(2, '0')} с` : `${seconds} с`;
}

function appendConversationStats(stats) {
    feedVariantEls.stats = feedBot({
        label: FEED_VARIANTS.stats.label,
        node: buildStatsNode(stats),
    });
    feedVariantEls.stats.classList.add('transcript-stats-message');
}

async function feedShowStats() {
    if (feedStats) {
        appendConversationStats(feedStats);
        feedMarkChip('stats', false);
        return;
    }
    const analysisId = currentAnalysisId;
    const chips = feedChipsEl;
    feedVariantPending.add('stats');
    feedMarkChip('stats', true);
    const wait = feedThinking('Считаю структуру разговора…');
    try {
        const response = await fetch(`${API_BASE_URL}/api/history/${analysisId}/stats`, { signal: requestTimeoutSignal(30_000) });
        const data = await response.json().catch(() => ({}));
        if (!response.ok) throw new Error(data.detail || `HTTP ${response.status}`);
        if (analysisId !== currentAnalysisId || chips !== feedChipsEl) return;
        wait.remove();
        appendConversationStats(data.stats || {});
    } catch (error) {
        console.error('Stats failed:', error);
        if (analysisId === currentAnalysisId && chips === feedChipsEl) {
            feedNote(`Не удалось посчитать статистику: ${error.message}`, 'error');
        }
    } finally {
        wait.remove();
        if (chips === feedChipsEl) {
            feedVariantPending.delete('stats');
            feedMarkChip('stats', false);
        }
    }
}

function buildStatsNode(stats) {
    const wrap = feedNode('div', 'stats-wrap');
    if (!stats.available) {
        wrap.appendChild(feedNode('p', 'stats-note',
            'Структура разговора доступна для записей с размеченными репликами.'));
        return wrap;
    }
    const list = feedNode('ul', 'stats-list');
    list.setAttribute('role', 'list');
    (stats.participants || []).forEach((participant) => {
        const row = feedNode('li', 'stats-row');
        const head = feedNode('div', 'stats-head');
        head.appendChild(feedNode('span', 'stats-speaker', participant.speaker));
        head.appendChild(feedNode('span', 'stats-share',
            `${Math.round((participant.share || 0) * 100)}%`));
        row.appendChild(head);
        const bar = feedNode('div', 'stats-bar');
        const fill = feedNode('div', 'stats-bar-fill');
        fill.style.width = `${(participant.share || 0) * 100}%`;
        bar.appendChild(fill);
        row.appendChild(bar);
        row.appendChild(feedNode('p', 'stats-meta',
            `${formatDuration(participant.speech_ms)} · Слов: ${participant.words}`));
        list.appendChild(row);
    });
    wrap.appendChild(list);
    wrap.appendChild(feedNode('p', 'stats-total',
        `Размеченная речь: ${formatDuration(stats.labelled_speech_ms)}, ${stats.labelled_words} слов`));
    if (stats.unlabelled_segments) {
        wrap.appendChild(feedNode('p', 'stats-note',
            `Реплик без метки говорящего: ${stats.unlabelled_segments}`));
    }
    wrap.appendChild(feedNode('p', 'stats-disclaimer', stats.note || ''));
    return wrap;
}

async function feedOpenVariant(kind, { force = false } = {}) {
    if (kind === 'transcription') {
        selectResultView('transcript');
        return;
    }
    const meta = FEED_VARIANTS[kind];
    const existing = feedVariantEls[kind];
    if (!force && existing && existing.isConnected) {
        feedFlash(existing);
        return;
    }
    if (feedVariantPending.has(kind)) return;
    feedUser(meta.label);
    if (kind === 'stats') {
        await feedShowStats();
        return;
    }
    if (!currentAnalysisId) {
        feedNote('Сначала дождитесь сохранения отчёта.', 'error');
        return;
    }

    const analysisId = currentAnalysisId;
    const chips = feedChipsEl;
    feedVariantPending.add(kind);
    feedMarkChip(kind, true);
    const wait = feedThinking(kind === 'summary' ? 'Готовлю сводку…' : 'Готовлю глубокий разбор…');
    try {
        const stillCurrent = () => chips === feedChipsEl && analysisId === currentAnalysisId;
        const data = await requestReportVariant(analysisId, kind, { force, stillCurrent });
        if (!data) return;
        const content = data.variant?.content;
        if (!content) throw new Error('модель вернула пустой результат');
        if (chips !== feedChipsEl || analysisId !== currentAnalysisId) return;
        wait.remove();
        if (force) existing?.remove();
        feedVariantEls[kind] = feedBot({
            label: meta.label,
            model: shortModelName(data.variant?.model_used),
            markdown: content,
            copyText: content,
            reportTitle: () => meta.label,
        });
    } catch (error) {
        console.error('Variant generation failed:', error);
        if (chips === feedChipsEl && analysisId === currentAnalysisId) {
            const message = `Не удалось сформировать «${meta.label.toLowerCase()}»`;
            feedNote(`${message}: ${error.message}`, 'error');
        }
    } finally {
        wait.remove();
        if (chips === feedChipsEl) {
            feedVariantPending.delete(kind);
            feedMarkChip(kind, false);
        }
    }
}

// An unconfirmed request can only read the local cache. A miss does not
// authorize the provider; the user must confirm the currently displayed route.
async function requestReportVariant(analysisId, kind, { force = false, stillCurrent = () => true } = {}) {
    const url = `${API_BASE_URL}/api/analyses/${encodeURIComponent(analysisId)}/variants`;
    const request = async ({ route, cacheOnly }) => {
        const body = new FormData();
        body.set('variant_type', kind);
        if (force) body.set('force', 'true');
        if (cacheOnly) body.set('cache_only', 'true');
        if (route) body.set('confirmed_text_route', JSON.stringify(route));
        const response = await fetch(url, { method: 'POST', body, signal: requestTimeoutSignal(480_000) });
        return { response, data: await response.json().catch(() => ({})) };
    };
    if (!force) {
        const { response, data } = await request({ cacheOnly: true });
        if (!stillCurrent()) return null;
        if (response.ok && data.cached === true) return data;
        if (response.status !== 409 || data.code !== 'text_route_confirmation_required') {
            throw new Error(data.detail || 'Не удалось прочитать сохранённый результат.');
        }
    }
    const route = await confirmTextDestination(
        kind === 'summary' ? 'Отправить содержимое встречи для создания сводки?' : 'Отправить содержимое встречи для глубокого разбора?',
        { stillCurrent },
    );
    if (!stillCurrent()) return null;
    const { response, data } = await request({ route });
    if (!response.ok) throw new Error(data.detail || `HTTP ${response.status}`);
    return data;
}

// ── Сценарии ─────────────────────────────────────────────────────────────────
function feedStart(text, sub) {
    clearChatDraft();
    historyDetailToken += 1;
    currentAnalysis = null;
    currentTranscription = null;
    currentAnalysisId = null;
    syncRecentSelection();
    currentAnalysisTitle = null;
    currentAnalysisFilename = null;
    resetVariants();
    renderAnalysisMetadata({});
    renderAnalysisWarnings([]);
    updateResultTitle();
    feedReset();
    showResults();
    feedUser(text, sub);
    updateChatVisibility();
    resultsSection.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function feedShowReport({ analysis, transcription, metadata, fresh, sourceLabel, sourceSub, exportSource, subtitleTiming, file, stats = null }) {
    if (!fresh) {
        feedReset();
        feedUser(sourceLabel, sourceSub).classList.add('meeting-source');
        meetingPlayer.restore(metadata.id, file || importQueue.fileFor(metadata.id),metadata.playback);
    }
    transcriptReview.set(metadata,metadata.id || exportSource?.id || currentAnalysisId);
    feedHasTranscription = Boolean(transcription);
    feedStats = stats;
    const previousTranscript = feedEl.querySelector('.transcription-wrap .transcription-text');
    if (previousTranscript) feedVariantEls.transcription = previousTranscript.closest('.msg');
    const previousStats = feedEl.querySelector('.stats-wrap');
    if (previousStats) feedVariantEls.stats = previousStats.closest('.msg');
    feedExportSource = exportSource;
    feedSubtitleTiming = subtitleTiming || 'unavailable';
    feedTranscriptionMeta = buildTranscriptionMeta(metadata || {}).text;
    const report = showChatReply({
        label: 'Отчёт',
        markdown: analysis,
        linkSources: true,
        copyText: analysis,
        reportTitle: () => currentAnalysisTitle || currentAnalysisFilename || 'Отчёт',
    }, { fullWidth: true, animate: fresh });
    resultTabs.hidden = false;
    resultTab('report').hidden = false;
    resultTab('transcript').hidden = !feedHasTranscription;
    selectResultView('report');
    feedShowChips({ reveal: false, stale: metadata?.report_stale });
    updateChatVisibility();
    return report;
}

function feedFail(message) {
    feedProgressDone('Обработка остановлена', true);
    feedNote(message, 'error');
    const heading = document.getElementById('resultTitle');
    if (heading && !heading.querySelector('input')) heading.textContent = 'Анализ не удался';
    updateChatVisibility();
}

(function initFeedInput() {
    const input = document.getElementById('chatInput');
    if (!input) return;
    input.addEventListener('input', () => {
        input.style.height = 'auto';
        input.style.height = Math.min(input.scrollHeight, 140) + 'px';
    });
})();
