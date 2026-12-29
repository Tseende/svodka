const workspace = document.querySelector('.workspace');

function showResults() {
    callVoice.pausePlayback();
    workspace.classList.add('has-results');
    resultsSection.style.display = 'flex';
    document.getElementById('backToQueue').hidden = !importQueue.active;
}

function hideResults() {
    resultsSection.style.display = 'none';
    workspace.classList.remove('has-results');
    feedReset();
}

function showError(message) {
    errorSection.style.display = 'block';
    errorMessage.textContent = message;
    errorSection.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function hideError() {
    errorSection.style.display = 'none';
}

async function saveAnalysis(result, transcriptId = null) {
    if (!result?.analysis && !result?.transcription?.trim()) return null;
    
    const formData = new FormData();
    if (!transcriptId && typeof meetingLibrary !== 'undefined' && meetingLibrary.folder) formData.append('folder_id', meetingLibrary.folder);
    formData.append('analysis_type', result.metadata?.analysis_type || 'Arbitrary');
    formData.append('length_mode', result.metadata?.length || lengthMode?.value || 'Medium');
    formData.append('analysis_result', result.analysis || '');
    if (transcriptId) formData.append('transcript_id', String(transcriptId));
    // The deep dive is now what carries the details the short report leaves out, so it
    // needs a source. Audio analyses have a transcript; text ones fall back to the
    // original input text.
    const deepDiveSource = result.transcription || result.source_text;
    if (!transcriptId && deepDiveSource) {
        formData.append('transcription', deepDiveSource);
        formData.append('source_kind', result.transcription ? 'audio' : 'text');
    }
    
    let segmentsFit = true;
    if (!transcriptId && result.segments?.length) {
        const segments = JSON.stringify(result.segments);
        if (new Blob([segments]).size <= 16 * 1024 * 1024) {
            formData.append('segments', segments);
        } else {
            segmentsFit = false;
        }
    }

    if (result.metadata?.analysis_model_used) {
        formData.append('model_used', result.metadata.analysis_model_used);
    }

    // Use the connector that actually produced this report, not current
    // settings or a previous meeting's consent.
    if (result.metadata?.text_route && typeof result.metadata.text_route === 'object') {
        formData.append('text_route', JSON.stringify(result.metadata.text_route));
    }
    
    if (result.metadata?.original_filename) {
        formData.append('original_filename', result.metadata.original_filename);
    }
    [
        'analysis_type_label',
        'transcription_requested_mode',
        'transcription_partial',
        'transcription_used_mode',
        'transcription_engine',
        'transcription_elapsed_seconds',
        'transcription_cost_usd',
        'transcription_fallback_reason',
        'speaker_attribution',
        'diarization_status',
        'diarization_failure_reason',
        'diarization_model',
        'diarization_speakers',
        'diarization_elapsed_seconds',
        'diarization_backend',
        'gigaam_backend',
        'transcription_models_used',
        'analysis_model_requested',
        'analysis_model_used',
        'analysis_model_fallback_reason',
        'report_word_count',
        'report_was_compressed',
        'report_was_truncated',
    ].forEach((field) => {
        const value = result.metadata?.[field];
        if (value !== undefined && value !== null) {
            formData.append(field, String(value));
        }
    });
    
    try {
        const response = await fetch(`${API_BASE_URL}/api/save_analysis`, {
            method: 'POST',
            body: formData,
            signal: requestTimeoutSignal(30_000),
        });
        if (response.ok) {
            const data = await response.json();
            return { id: data.id, segmentsSaved: segmentsFit && data.segments_saved !== false };
        }
    } catch (error) {
        console.error('Error saving analysis:', error);
    }
    return null;
}

// ── История: список с группировкой по дням, поиском и переименованием ─────────
const HistoryUtils = window.OpenSpeekHistoryUtils;
let historyQuery = '';
let historyOffset = 0;
let historyLoadToken = 0;
let historyDetailToken = 0;
let oldestFirst = false;
document.addEventListener('history-order', event => {
    oldestFirst = event.detail.oldest;
    void loadHistory();
});
let historyDetailRequestId = null;

function renderHistoryLoadStatus(message = '') {
    const status = document.getElementById('historyLoadStatus');
    if (!status) return;
    status.hidden = !message;
    document.getElementById('historyLoadMessage').textContent = message;
}
async function loadHistory({ append = false } = {}) {
    const historyList = document.getElementById('historyList');
    if (!historyList) return;

    const more = document.getElementById('historyMoreBtn');
    if (append && more.disabled) return;
    const token = ++historyLoadToken;
    more.disabled = true;
    const offset = append ? historyOffset : 0;
    const params = new URLSearchParams({ limit: String(HISTORY_LIMIT), offset: String(offset) });
    if (meetingLibrary.folder) params.set('folder_id', meetingLibrary.folder);
    if (oldestFirst) params.set('oldest', 'true');
    if (historyQuery) {
        params.set('q', historyQuery);
        if (!append) void loadTranscriptHits(historyQuery);
    }

    try {
        const response = await fetch(`${API_BASE_URL}/api/history?${params}`);
        if (!response.ok) {
            throw new Error('Failed to load history');
        }
        const data = await response.json();
        if (token !== historyLoadToken) return; // a newer search superseded this one
        if (data.status !== 'success') throw new Error('Failed to load history');
        renderHistory(data.history || [], { append });
        renderHistoryLoadStatus();
    } catch (error) {
        if (token === historyLoadToken) {
            console.error('Error loading history:', error);
            renderHistoryLoadStatus(historyList.children.length
                ? 'Не удалось обновить историю. Показан предыдущий список.'
                : 'Не удалось загрузить историю.');
        }
    } finally {
        if (token === historyLoadToken) more.disabled = false;
    }
}

// ── Поиск по расшифровкам: встреча, цитата и таймкод, переход к реплике ────────
let transcriptHitToken = 0;
let transcriptNavigationToken = 0;
const TRANSCRIPT_HIT_LIMIT = 20;

function clearTranscriptHits() {
    transcriptHitToken += 1;
    const container = document.getElementById('historyHits');
    if (!container) return;
    container.replaceChildren();
    container.hidden = true;
}

function formatHitTime(ms) {
    if (ms === null || ms === undefined) return '';
    const total = Math.floor(Number(ms) / 1000);
    const pad = value => String(value).padStart(2, '0');
    return `${pad(Math.floor(total / 3600))}:${pad(Math.floor(total / 60) % 60)}:${pad(total % 60)}`;
}

// The snippet comes from the server with <mark> around the match. Build it from text
// nodes so the transcript text is never parsed as HTML.
function buildSnippet(snippet) {
    const fragment = document.createDocumentFragment();
    String(snippet || '').split(/(<mark>[\s\S]*?<\/mark>)/).forEach(part => {
        if (!part) return;
        const marked = part.match(/^<mark>([\s\S]*?)<\/mark>$/);
        if (marked) {
            const el = document.createElement('mark');
            el.textContent = marked[1];
            fragment.appendChild(el);
        } else {
            fragment.appendChild(document.createTextNode(part));
        }
    });
    return fragment;
}

async function loadTranscriptHits(query, offset = 0) {
    const container = document.getElementById('historyHits');
    if (!container) return;
    const token = ++transcriptHitToken;
    const more = container.querySelector('.history-hit-more');
    if (!offset) {
        container.hidden = false;
        container.replaceChildren(historyElement('p', 'history-hits-label', 'Ищем в расшифровках…'));
    } else {
        more.disabled = true;
    }
    try {
        const params = new URLSearchParams({ q: query, limit: String(TRANSCRIPT_HIT_LIMIT + 1), offset: String(offset) });
        if (meetingLibrary.folder) params.set('folder_id', meetingLibrary.folder);
        const response = await fetch(`${API_BASE_URL}/api/history/search?${params}`);
        if (!response.ok) throw new Error('Transcript search failed');
        const data = await response.json();
        if (token !== transcriptHitToken || query !== historyQuery) return;
        const hits = data.results || [];
        if (!offset) {
            container.replaceChildren(historyElement('p', 'history-hits-label',
                hits.length ? 'Совпадения в расшифровках' : 'В расшифровках совпадений нет.'));
        }
        more?.remove();
        renderTranscriptHits(container, hits.slice(0, TRANSCRIPT_HIT_LIMIT));
        if (hits.length > TRANSCRIPT_HIT_LIMIT) {
            const button = historyElement('button', 'nav-item history-more history-hit-more', 'Ещё цитаты');
            button.type = 'button';
            button.addEventListener('click', () => void loadTranscriptHits(query, offset + TRANSCRIPT_HIT_LIMIT));
            container.appendChild(button);
        }
    } catch (error) {
        if (token !== transcriptHitToken) return;
        console.error('Error searching transcripts:', error);
        if (more) {
            more.textContent = 'Повторить поиск цитат';
            more.disabled = false;
        } else {
            container.replaceChildren(historyElement('p', 'history-hits-label', 'Не удалось найти цитаты.'));
        }
    }
}

function renderTranscriptHits(container, hits) {
    hits.forEach(hit => {
        const button = historyElement('button', 'history-hit');
        button.type = 'button';
        const head = historyElement('span', 'history-hit-head');
        head.appendChild(historyElement('span', 'history-hit-title', HistoryUtils.deriveTitle(hit).text));
        const time = formatHitTime(hit.start_ms);
        if (time) head.appendChild(historyElement('span', 'history-hit-time', time));
        button.appendChild(head);
        if (hit.speaker) button.appendChild(historyElement('span', 'history-hit-speaker', hit.speaker));
        const quote = historyElement('span', 'history-hit-quote');
        quote.appendChild(buildSnippet(hit.snippet));
        button.appendChild(quote);
        button.addEventListener('click', () => void openTranscriptHit(hit));
        container.appendChild(button);
    });
}

async function openTranscriptHit(hit) {
    const navigation = ++transcriptNavigationToken;
    if (!await loadAnalysisDetail(hit.analysis_id) || navigation !== transcriptNavigationToken) return;
    const detail = historyDetailToken;
    if (currentAnalysisId !== hit.analysis_id || !currentTranscription) return;
    if (!feedVariantEls.transcription?.isConnected) {
        feedShowTranscription(feedHasTranscription ? undefined : 'Текст встречи');
    }
    resultTab('transcript').hidden = false;
    selectResultView('transcript');
    // Use the editor's segment load. A second request can replace the selected
    // turn or switch an untimed search result back to the timed view.
    const message = feedVariantEls.transcription;
    await message?.reviewReady;
    if (navigation !== transcriptNavigationToken || detail !== historyDetailToken
        || !message?.isConnected || message !== feedVariantEls.transcription
        || feedEl.dataset.view !== 'transcript') return;
    const text = message.querySelector('.transcription-text');
    if (!text) return;
    if ((hit.segment_idx != null) !== (text.dataset.timed === 'true')) {
        text.closest('.transcription-wrap')?.querySelector('.transcription-view-toggle')?.click();
    }
    if (text.classList.contains('is-collapsed')) text.closest('.transcription-wrap')?.querySelector('.msg-more')?.click();
    const turn = hit.segment_idx == null ? null : text.querySelector(`[data-segment-index="${Number(hit.segment_idx)}"]`);
    requestAnimationFrame(() => {
        const target = turn || text;
        if (!target.isConnected || navigation !== transcriptNavigationToken || detail !== historyDetailToken
            || feedEl.dataset.view !== 'transcript') return;
        target.scrollIntoView({ behavior: 'smooth', block: turn ? 'center' : 'start' });
        if (turn) {
            turn.focus({ preventScroll: true });
            turn.classList.add('is-hit');
            setTimeout(() => turn.classList.remove('is-hit'), 2400);
        }
    });
    return turn;
}

function historyElement(tag, className, text) {
    const el = document.createElement(tag);
    if (className) el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
}

function renderHistoryEmpty(historyList) {
    historyList.appendChild(historyElement('p', 'history-empty', historyQuery
        ? 'В названиях и отчётах совпадений нет.'
        : meetingLibrary.folder ? 'В папке пока нет встреч.' : 'Здесь появятся сохранённые встречи.'));
    if (!historyQuery && meetingLibrary.folder) {
        const all = historyElement('button', 'btn btn-quiet btn-small', 'Показать все встречи');
        all.type = 'button';
        all.onclick = () => meetingLibrary.showAll();
        historyList.appendChild(all);
    }
}

function syncRecentSelection() {
    document.querySelectorAll('.history-main').forEach(button => {
        if (button.dataset.analysisId === String(currentAnalysisId)) {
            button.setAttribute('aria-current', 'true');
        } else {
            button.removeAttribute('aria-current');
        }
    });
}

function buildHistoryRow(item) {
    const row = historyElement('div', 'history-row');
    const titleInfo = HistoryUtils.deriveTitle(item);

    const main = historyElement('button', 'history-main');
    main.append(historyElement('span','history-title',titleInfo.text));
    const timestamp = HistoryUtils.formatDateTime(item.timestamp);
    if (timestamp) main.append(historyElement('span','history-time',timestamp));
    main.type = 'button';
    main.title = titleInfo.text;
    main.dataset.analysisId = item.id;
    main.addEventListener('click', () => void loadAnalysisDetail(item.id));
    row.appendChild(main);

    const actions = historyElement('div', 'history-actions');
    const rename = historyElement('button', 'icon-button icon-button-small');
    rename.type = 'button';
    rename.title = 'Переименовать';
    rename.setAttribute('aria-label', 'Переименовать встречу');
    rename.appendChild(appIcon('i-pencil'));
    rename.addEventListener('click', () => startHistoryRename(row, item));
    const remove = historyElement('button', 'icon-button icon-button-small icon-button-danger');
    remove.type = 'button';
    remove.title = 'Удалить';
    remove.setAttribute('aria-label', 'Удалить встречу');
    remove.appendChild(appIcon('i-trash'));
    remove.addEventListener('click', () => deleteAnalysis(item.id));
    meetingLibrary.addMove(actions,item);
    actions.append(rename, remove);
    row.appendChild(actions);
    return row;
}

function renderHistory(history, { append = false } = {}) {
    const historyList = document.getElementById('historyList');
    const more = document.getElementById('historyMoreBtn');
    if (!historyList) return;

    if (!append) {
        historyList.textContent = '';
        historyOffset = 0;
    }

    if (!history.length && !append) {
        renderHistoryEmpty(historyList);
        more.hidden = true;
        return;
    }

    let group = historyList.lastElementChild?.dataset.group;
    for (const item of history) {
        const label = HistoryUtils.groupLabel(item.timestamp);
        if (group !== label) historyList.appendChild(historyElement('h3', 'history-day', label));
        const row = buildHistoryRow(item);
        row.dataset.group = group = label;
        historyList.appendChild(row);
    }
    historyOffset += history.length;
    more.hidden = history.length < HISTORY_LIMIT;
    syncRecentSelection();
}

async function renameAnalysis(analysisId, title) {
    const response = await fetch(`${API_BASE_URL}/api/history/${analysisId}`, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ title }),
    });
    if (!response.ok) {
        throw new Error('Не удалось переименовать встречу');
    }
    const data = await response.json();
    if (analysisId === currentAnalysisId) {
        currentAnalysisTitle = data.title || null;
        updateResultTitle();
    }
    if (data.title) {
        const recent = Array.from(document.querySelectorAll('.history-main'))
            .find(button => button.dataset.analysisId === String(analysisId));
        if (recent) {
            recent.title = data.title;
            recent.querySelector('.history-title').textContent = data.title;
        }
    }
    if (historyQuery) void loadHistory();
    return data.title || null;
}

// Inline editor shared by the list rows and the report heading.
function attachTitleEditor(input, { initial, onSave, onDone }) {
    let finished = false;
    const finish = async (save) => {
        if (finished) return;
        finished = true;
        const value = input.value.trim();
        if (save && value !== initial) {
            try {
                await onSave(value);
            } catch (error) {
                console.error(error);
                showError(error.message);
            }
        }
        onDone();
    };
    input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') { event.preventDefault(); finish(true); }
        else if (event.key === 'Escape') { event.preventDefault(); finish(false); }
    });
    input.addEventListener('blur', () => finish(true));
    input.addEventListener('click', (event) => event.stopPropagation());
    input.focus();
    input.select();
}

function startHistoryRename(row, item) {
    const titleEl = row.querySelector('.history-main');
    if (!titleEl) return;
    const initial = titleEl.querySelector('.history-title')?.textContent || titleEl.title;
    const input = historyElement('input', 'history-title-input');
    input.type = 'text';
    input.maxLength = 200;
    input.value = initial;
    input.setAttribute('aria-label', 'Название встречи');
    titleEl.replaceWith(input);
    attachTitleEditor(input, {
        initial,
        onSave: async value => {
            item.title = await renameAnalysis(item.id, value);
            titleEl.title = HistoryUtils.deriveTitle(item).text;
            titleEl.querySelector('.history-title').textContent = titleEl.title;
        },
        onDone: () => {
            const restoreFocus = document.activeElement === input;
            input.replaceWith(titleEl);
            syncRecentSelection();
            if (restoreFocus) titleEl.focus();
        },
    });
}

function updateResultTitle() {
    const heading = document.getElementById('resultTitle');
    const button = document.getElementById('renameResultBtn');
    if (!heading || heading.querySelector('input')) return;
    if (currentAnalysisId && (currentAnalysis || currentTranscription)) {
        heading.textContent = HistoryUtils.deriveTitle({
            title: currentAnalysisTitle,
            original_filename: currentAnalysisFilename,
            preview: String(currentAnalysis || currentTranscription).slice(0, 200),
            transcription_only: !currentAnalysis,
        }).text;
        button?.classList.remove('is-hidden');
    } else {
        heading.textContent = currentAnalysis ? 'Готовый отчёт' : currentTranscription ? 'Расшифровка готова' : 'Идёт анализ…';
        button?.classList.add('is-hidden');
    }
    heading.title = heading.textContent;
}

function startResultRename() {
    const heading = document.getElementById('resultTitle');
    if (!heading || !currentAnalysisId || heading.querySelector('input')) return;
    const initial = heading.textContent;
    const analysisId = currentAnalysisId;
    const input = historyElement('input', 'result-title-input');
    input.type = 'text';
    input.maxLength = 200;
    input.value = initial;
    input.setAttribute('aria-label', 'Название встречи');
    heading.textContent = '';
    heading.appendChild(input);
    attachTitleEditor(input, {
        initial,
        onSave: (value) => renameAnalysis(analysisId, value),
        onDone: () => { heading.textContent = ''; updateResultTitle(); },
    });
}

(function initHistoryControls() {
    let timer;
    document.addEventListener('history-query-changed', ({ detail }) => {
        const query = detail.query.trim();
        if (query === historyQuery && !detail.immediate) return;
        clearTimeout(timer);
        historyQuery = query;
        historyLoadToken += 1;
        clearTranscriptHits();
        if (!query || detail.immediate) {
            void loadHistory();
        } else {
            timer = setTimeout(() => void loadHistory(), 250);
        }
    });
    document.getElementById('retryHistory')?.addEventListener('click', () => {
        if (typeof serviceReady !== 'undefined' && !serviceReady) void checkLocalService();
        else void loadHistory();
    });
    document.getElementById('historyMoreBtn').addEventListener('click', () => void loadHistory({ append: true }));
    document.getElementById('renameResultBtn').addEventListener('click', startResultRename);
})();

async function loadAnalysisDetail(analysisId, force = false) {
    if (!canSwitchTranscript()) return;
    const token = ++historyDetailToken;
    historyDetailRequestId = analysisId;
    if (!force && analysisId === currentAnalysisId) {
        resultsSection.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
        return true;
    }
    try {
        const response = await fetch(`${API_BASE_URL}/api/history/${analysisId}`);
        if (!response.ok) {
            throw new Error('Failed to load analysis');
        }
        const data = await response.json();
        if (token !== historyDetailToken || transcriptInProgress()) return;
        if (data.status === 'success' && data.analysis) {
            const file = analysisId === currentAnalysisId && typeof meetingPlayer !== 'undefined' ? meetingPlayer.file : null;
            if (analysisId !== currentAnalysisId) clearChatDraft();
            currentAnalysis = data.analysis.analysis_result;
            currentTranscription = data.analysis.transcription;
            currentAnalysisId = analysisId;
            currentAnalysisTitle = data.analysis.title || null;
            currentAnalysisFilename = data.analysis.original_filename || null;
            const savedType = Array.from(analysisType.options).find(option =>
                option.value === data.analysis.analysis_type && !option.disabled
            );
            if (savedType) {
                analysisType.value = savedType.value;
                syncCustomSelect(analysisType);
            }
            resetVariants();
            renderAnalysisMetadata(data.analysis);
            updateResultTitle();
            renderAnalysisWarnings([], data.analysis);
            const sourceSub = [
                data.analysis.analysis_type_label || HistoryUtils.typeLabel(data.analysis.analysis_type),
                data.analysis.analysis_type_label ? '' : HistoryUtils.lengthLabel(data.analysis.length_mode),
                HistoryUtils.formatDateTime(data.analysis.timestamp),
            ].filter(Boolean).join(' · ');
            if (!currentAnalysis && currentTranscription) {
                feedReset();
                meetingPlayer.restore(analysisId,file || importQueue.fileFor(analysisId),data.analysis.playback);
                showResults();
                feedUser(data.analysis.original_filename || 'Расшифровка', HistoryUtils.formatDateTime(data.analysis.timestamp));
                renderStandaloneTranscript({
                    transcription: currentTranscription,
                    metadata: data.analysis,
                    subtitleTiming: data.analysis.subtitle_timing,
                }, { historyId: analysisId });
                syncRecentSelection();
                resultsSection.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
                return true;
            }
            const record = data.analysis;
            const hasAudioSource = record.source_kind
                ? record.source_kind === 'audio'
                : Boolean(record.transcription_used_mode || record.transcription_engine
                    || record.subtitle_timing === 'exact'
                    || (record.subtitle_timing === 'approximate' && !isTextFile({ name: record.original_filename || '' })));
            feedShowReport({
                analysis: data.analysis.analysis_result,
                transcription: hasAudioSource ? currentTranscription : null,
                metadata: data.analysis,
                fresh: false,
                exportSource: { kind: 'history', id: analysisId },
                subtitleTiming: hasAudioSource ? record.subtitle_timing : 'unavailable',
                sourceLabel: data.analysis.original_filename || 'Текст встречи',
                sourceSub,
                file,
            });
            showResults();
            setVariantActionsEnabled(true);
            syncRecentSelection();
            resultsSection.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
            await loadChatHistory();
            return token === historyDetailToken;
        }
    } catch (error) {
        if (token !== historyDetailToken) return;
        console.error('Error loading analysis detail:', error);
        showError('Не удалось открыть встречу.');
    }
}

async function deleteAnalysis(analysisId) {
    if (!confirm('Удалить встречу, её текст, отчёт, варианты и чат? Локальная копия аудио и связанный черновик также будут удалены. Экспортированные файлы останутся.')) return;

    try {
        const response = await fetch(`${API_BASE_URL}/api/history/${analysisId}`, {
            method: 'DELETE'
        });
        if (response.ok) {
            importQueue.forget(analysisId);
            if (recoveryDrafts.some(d => d.history_id === analysisId && d.id === callRecordingId)) forgetDeletedCapture();
            if (analysisId === historyDetailRequestId) historyDetailToken += 1;
            if (analysisId === currentAnalysisId) {
                currentAnalysisId = null;
                currentAnalysisTitle = null;
                syncRecentSelection();
                hideResults();
                updateChatVisibility();
            }
            void loadRecoveryDrafts();
            void loadHistory();
        } else {
            showError('Не удалось удалить встречу из истории.');
        }
    } catch (error) {
        console.error('Error deleting analysis:', error);
        showError('Не удалось удалить встречу из истории.');
    }
}
