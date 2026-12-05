// svodka Isolated App - Frontend Logic

// The desktop shell forwards relative API requests to the local backend.
const API_BASE_URL = '';

// Store current analysis result for downloads
let currentAnalysis = null;
let currentTranscription = null;
let currentAnalysisId = null;
let currentAnalysisTitle = null;
let currentAnalysisFilename = null;

// History state
const HISTORY_LIMIT = 30;

let recordedBlob = null;
const DEFAULT_INPUT_MODE = 'record';
let currentInputMode = DEFAULT_INPUT_MODE;
const MIN_RECORDING_BYTES = 2048;

// DOM Elements
const textInput = document.getElementById('textInput');
const audioInput = document.getElementById('audioInput');
const audioBrowseBtn = document.getElementById('audioBrowseBtn');
const fileInfo = document.getElementById('fileInfo');
const analysisType = document.getElementById('analysisType');
const lengthMode = document.getElementById('lengthMode');
const microphoneSelect = document.getElementById('microphoneSelect');
const callParticipantCountSelect = document.getElementById('callParticipantCount');
const callParticipantHint = document.getElementById('callParticipantHint');
const refreshDevicesBtn = document.getElementById('refreshDevicesBtn');
const checkAudioBtn = document.getElementById('checkAudioBtn');
const analyzeBtn = document.getElementById('analyzeBtn');
const transcribeOnlyBtn = document.getElementById('transcribeOnlyBtn');
const transcriptionModeSelect = document.getElementById('transcriptionMode');
const gigaamSetup = document.getElementById('gigaamSetup');
const gigaamSetupMessage = document.getElementById('gigaamSetupMessage');
const gigaamSetupProgress = document.getElementById('gigaamSetupProgress');
const retryGigaamSetup = document.getElementById('retryGigaamSetup');
let gigaamPreparationInProgress = false;
let analysisInProgress = false;
function updateCallParticipantHint() {
    if (!callParticipantHint) return;
    const count = Number(callParticipantCountSelect?.value) || DEFAULT_CALL_PARTICIPANTS;
    if (count >= MAX_CALL_PARTICIPANTS) {
        callParticipantHint.textContent = 'Модель различает до 8 удалённых голосов: часть участников может остаться без отдельных меток.';
    } else if (count >= 3) {
        callParticipantHint.textContent = 'svodka локально разделит удалённые голоса через Nemotron.';
    } else {
        callParticipantHint.textContent = 'Разметка по каналам: микрофон и системный звук.';
    }
}

function initCallParticipantCount() {
    if (!callParticipantCountSelect) return;
    const saved = loadCallParticipantCount();
    callParticipantCountSelect.value = String(saved);
    updateCallParticipantHint();
    callParticipantCountSelect.addEventListener('change', () => {
        saveCallParticipantCount(callParticipantCountSelect.value);
        updateCallParticipantHint();
    });
}

function readCallParticipantCount() {
    const count = Number(callParticipantCountSelect?.value);
    return Number.isInteger(count) && count >= 2 ? count : DEFAULT_CALL_PARTICIPANTS;
}

function isLikelyVideoFile(file) {
    if (!file) return false;
    const type = String(file.type || '').toLowerCase();
    if (type.startsWith('video/')) return true;
    if (type.startsWith('audio/')) return false;
    const extension = String(file.name || '').split('.').pop().toLowerCase();
    return ['mp4', 'mkv', 'webm', 'mov', 'm4v', 'avi'].includes(extension);
}

let diarizationPreparePromise = null;
async function prepareDiarization() {
    if (diarizationPreparePromise) return diarizationPreparePromise;
    diarizationPreparePromise = (async () => {
        const deadline = Date.now() + 20 * 60 * 1000;
        try {
            const prepared = await fetch(`${API_BASE_URL}/api/transcription/diarization/prepare`, { method: 'POST' });
            if (!prepared.ok) return false;
            for (;;) {
                if (Date.now() > deadline) {
                    console.warn('Diarization preparation timed out');
                    return false;
                }
                const response = await fetch(`${API_BASE_URL}/api/transcription/diarization/status`);
                if (!response.ok) return false;
                const status = await response.json();
                if (status.state === 'ready') return true;
                if (status.state === 'error') {
                    console.warn('Diarization preparation failed:', status.message || status.state);
                    return false;
                }
                if (status.state === 'downloading') {
                    const downloaded = Number(status.downloaded_bytes);
                    const total = Number(status.total_bytes);
                    const percent = Number.isFinite(downloaded) && Number.isFinite(total) && total > 0
                        ? Math.max(0, Math.min(100, Math.floor(100 * downloaded / total)))
                        : 0;
                    feedProgressStep('prepare', `Скачиваем модель разделения говорящих · ${percent}%`);
                } else {
                    feedProgressStep('prepare', 'Проверяем модель разделения говорящих');
                }
                await new Promise(resolve => setTimeout(resolve, 500));
            }
        } catch (error) {
            console.warn('Diarization preparation failed:', error);
            return false;
        }
    })().finally(() => {
        diarizationPreparePromise = null;
    });
    return diarizationPreparePromise;
}

initCallParticipantCount();

function renderGigaamSetup({ state, downloaded_bytes, total_bytes, message }) {
    gigaamSetup.hidden = state === 'ready' || transcriptionModeSelect.value !== LOCAL_TRANSCRIPTION_MODE;
    retryGigaamSetup.hidden = state !== 'error';
    gigaamSetupProgress.hidden = state === 'error';
    if (state === 'ready') return;

    let text = 'Проверяем файлы модели GigaAM…';
    if (state === 'downloading') {
        text = 'Скачиваем GigaAM для локальной расшифровки…';
        if (Number.isFinite(downloaded_bytes) && Number.isFinite(total_bytes) && total_bytes > 0) {
            const percent = Math.max(0, Math.min(100, Math.floor(100 * downloaded_bytes / total_bytes)));
            gigaamSetupProgress.max = 100;
            gigaamSetupProgress.value = percent;
            text = `Скачиваем GigaAM для локальной расшифровки · ${percent}%`;
        } else {
            gigaamSetupProgress.removeAttribute('value');
        }
    } else {
        gigaamSetupProgress.removeAttribute('value');
        if (state === 'error') text = message;
    }
    if (gigaamSetupMessage.textContent !== text) gigaamSetupMessage.textContent = text;
}

async function prepareGigaamOnStartup() {
    if (gigaamPreparationInProgress || transcriptionModeSelect.value !== LOCAL_TRANSCRIPTION_MODE) return;
    gigaamPreparationInProgress = true;
    try {
        const start = await fetch(`${API_BASE_URL}/api/transcription/gigaam/prepare`, {
            method: 'POST', signal: AbortSignal.timeout(10_000),
        });
        if (!start.ok) throw new Error(`HTTP ${start.status}`);

        const deadline = Date.now() + 30 * 60_000;
        while (Date.now() < deadline) {
            const response = await fetch(`${API_BASE_URL}/api/transcription/gigaam/status`, {
                cache: 'no-store', signal: AbortSignal.timeout(10_000),
            });
            if (!response.ok) throw new Error(`HTTP ${response.status}`);
            const status = await response.json();
            renderGigaamSetup(status);
            if (status.state === 'ready' || status.state === 'error') return;
            await new Promise(resolve => setTimeout(resolve, 800));
        }
        throw new Error('GigaAM setup status timed out');
    } catch (error) {
        console.warn('GigaAM setup status unavailable:', error);
        renderGigaamSetup({ state: 'error', message: 'Не удалось получить статус загрузки GigaAM.' });
    } finally {
        gigaamPreparationInProgress = false;
    }
}

bindAnalysisPreferences(lengthMode, transcriptionModeSelect, () => {
    if (transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE) {
        void prepareGigaamOnStartup();
    } else {
        gigaamSetup.hidden = true;
    }
});
retryGigaamSetup.addEventListener('click', prepareGigaamOnStartup);
const clearBtn = document.getElementById('clearBtn');
const serviceStatus = document.getElementById('serviceStatus');
const resultsSection = document.getElementById('resultsSection');
const analysisWarnings = document.getElementById('analysisWarnings');
const errorSection = document.getElementById('errorSection');
const errorMessage = document.getElementById('errorMessage');
const analysisMeta = document.getElementById('analysisMeta');

// ── Chat ──
const chatInput = document.getElementById('chatInput');
const chatSendBtn = document.getElementById('chatSendBtn');
let chatSending = false;

if (chatSendBtn) chatSendBtn.addEventListener('click', sendChatMessage);
if (chatInput) {
    chatInput.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); sendChatMessage(); }
    });
}

function bindDesktopActions() {
    const actions = [
        ['callRecordBtn', () => void toggleCallRecording()],
        ['analyzeBtn', () => void startAnalysis()],
        ['transcribeOnlyBtn', () => void startAnalysis(true)],
        ['clearBtn', () => clearAll()],
        ['newTranscript', () => startNewTranscript()],
        ['openSettings', () => void openSettingsWindow()],
    ];
    for (const [id, handler] of actions) {
        document.getElementById(id)?.addEventListener('click', handler);
    }
}

bindDesktopActions();

audioInput.addEventListener('change', handleFileSelect);
if (audioBrowseBtn) {
    audioBrowseBtn.addEventListener('click', () => audioInput.click());
}
if (refreshDevicesBtn) {
    refreshDevicesBtn.addEventListener('click', () => {
        refreshAudioDeviceLists();
    });
}
if (checkAudioBtn) {
    checkAudioBtn.addEventListener('click', () => {
        runAudioDiagnostic().catch(error => {
            console.error('Audio diagnostic failed:', error);
            showError('Не удалось проверить звук: ' + error.message);
        });
    });
}

microphoneSelect.addEventListener('change', saveMicrophonePreference);

initCustomSelects();
const refreshReportTypeVisibility = initReportTypeVisibility(analysisType);
initReportTemplatePicker(analysisType, refreshReportTypeVisibility);

// The upload endpoint validates by extension, so keep the same list here.
const TEXT_FILE_EXTENSIONS = ['.txt', '.md'];
const DROPPABLE_EXTENSIONS = ['.ogg', '.oga', '.opus', '.mp3', '.wav', '.m4a', '.aac', '.flac', '.webm', '.mp4', '.mov', '.m4v', '.avi', '.mkv', '.mka', '.aiff', '.aif', '.caf', ...TEXT_FILE_EXTENSIONS];

function isTextFile(file) {
    if (!file) return false;
    const dot = file.name.lastIndexOf('.');
    const extension = dot >= 0 ? file.name.slice(dot).toLowerCase() : '';
    return TEXT_FILE_EXTENSIONS.includes(extension) || file.type === 'text/plain';
}

// Keep the desktop webview on the current page when a file is dropped outside the upload area.
window.addEventListener('dragover', (event) => event.preventDefault());
window.addEventListener('drop', (event) => event.preventDefault());

initFileDropZone();

textInput.addEventListener('input', updatePrimaryActionState);

if (navigator.mediaDevices && navigator.mediaDevices.addEventListener) {
    navigator.mediaDevices.addEventListener('devicechange', () => {
        refreshAudioDeviceLists().catch(error => console.warn('devicechange refresh failed:', error));
    });
}

function describeAnalysisInput(mode, text, file) {
    let label;
    if (mode === 'text') {
        label = `Текст встречи · ${text.length.toLocaleString('ru-RU')} симв.`;
    } else if (mode === 'upload') {
        label = file?.name || 'Файл';
        if (isTextFile(file)) label += ` · ${text.length.toLocaleString('ru-RU')} симв.`;
    } else {
        label = 'Запись звонка';
    }
    const sub = [
        getSelectLabel(analysisType, analysisType.value),
        analysisType.value.startsWith('Custom-') ? '' : HistoryUtils.lengthLabel(lengthMode?.value),
    ].filter(Boolean).join(' · ');
    return { label, sub };
}

async function startAnalysis(transcribeOnly = false, mode = currentInputMode) {
    if (analysisInProgress) return;
    hideError();

    let text = textInput.value.trim();

    let valid = false;
    if (mode === 'text') {
        valid = text.length > 0;
        if (!valid) {
            showError('Введите текст встречи или переключитесь на файл или запись.');
            return;
        }
    } else if (mode === 'upload') {
        valid = audioInput.files.length > 0;
        if (!valid) {
            showError('Выберите файл для анализа: аудио или текст (.txt).');
            return;
        }
    } else if (mode === 'record') {
        valid = recordedBlob?.size >= MIN_RECORDING_BYTES;
        if (!valid) {
            showError('Запись пустая или слишком короткая. Запишите хотя бы несколько секунд речи.');
            return;
        }
    }

    if (!valid) {
        showError('Выберите источник данных для анализа.');
        return;
    }

    // A text file goes through the same path as pasted text: no transcription.
    const uploadedFile = mode === 'upload' ? audioInput.files[0] : null;
    const uploadedTextFile = isTextFile(uploadedFile);
    const recording = mode === 'record' ? recordedBlob : null;
    analysisInProgress = true;
    updatePrimaryActionState();

    try {
        if (uploadedTextFile) {
            try {
                text = (await uploadedFile.text()).trim();
            } catch (error) {
                showError(`Не удалось прочитать файл: ${error.message || 'неизвестная ошибка'}`);
                return;
            }
            if (!text) {
                showError('Файл пустой: в нём нет текста для анализа.');
                return;
            }
        }
        const source = describeAnalysisInput(mode, text, uploadedFile);
        feedStart(source.label, transcribeOnly ? 'Расшифровка аудио' : source.sub);
        let result;
        if (mode === 'text' || uploadedTextFile) {
            result = await analyzeText(text);
            if (uploadedTextFile && result) {
                result.metadata = { ...(result.metadata || {}), original_filename: uploadedFile.name };
            }
        } else {
            result = await analyzeAudio(transcribeOnly, { recording, file: uploadedFile });
        }
        
        if (result && ['success', 'transcribed'].includes(result.status)) {
            if (transcribeOnly) await displayTranscriptionResult(result, recording);
            else {
                if (result.status === 'success') consumeRecordedAudio(recording);
                await displayResults(result, recording);
            }
        } else {
            throw new Error('Неожиданный ответ от сервера');
        }
        
    } catch (error) {
        console.error('Analysis error:', error);
        feedFail(`Ошибка ${transcribeOnly ? 'расшифровки' : 'анализа'}: ${error.message || 'Неизвестная ошибка'}`);
    } finally {
        analysisInProgress = false;
        updatePrimaryActionState();
    }
}

async function analyzeText(text) {
    feedProgressStart([
        ['prepare', 'Подготовка текста'],
        ['report', 'Подготовка отчёта'],
        ['save', 'Сохранение в «Недавние»'],
    ], 'prepare');
    
    const formData = new FormData();
    formData.append('text', text);
    formData.append('analysis_type', analysisType.value);
    formData.append('length_mode', lengthMode?.value || 'Medium');
    
    feedProgressStep('report');
    const response = await fetch(`${API_BASE_URL}/api/analyze_text`, {
        method: 'POST',
        body: formData
    });
    
    if (!response.ok) {
        const errorData = await response.json().catch(() => ({}));
        throw new Error(errorData.detail || `HTTP ${response.status}`);
    }
    
    const result = await response.json();
    if (result.status !== 'success' || !result.analysis) throw new Error('Сервер не вернул отчёт.');
    return result;
}

async function analyzeAudio(transcribeOnly, { recording, file } = {}) {
    const steps = [
        ['prepare', 'Подготовка аудио'],
        ['transcribe', 'Распознавание речи'],
        ['speakers', 'Разделение говорящих', true],
        ['format', 'Подготовка расшифровки'],
    ];
    if (!transcribeOnly) steps.push(['report', 'Подготовка отчёта'], ['save', 'Сохранение в «Недавние»']);
    feedProgressStart(steps, 'prepare');
    const transcriptionMode = transcriptionModeSelect.value;
    if (transcriptionMode === CLOUD_TRANSCRIPTION_MODE && !ensureCloudTranscriptionConsent()) {
        throw new Error('Облачная расшифровка отменена. На компьютере можно расшифровать через GigaAM.');
    }

    const isCallRecording = Boolean(recording);
    const participantCount = isCallRecording ? (recordedParticipantCount || 2) : null;
    const needsDiarization = (isCallRecording && participantCount >= 3)
        || (!recording && isLikelyVideoFile(file));
    if (needsDiarization) {
        feedProgressStep('prepare', 'Проверяем модель разделения говорящих');
        await prepareDiarization();
    }

    const formData = new FormData();
    
    if (recording?.size >= MIN_RECORDING_BYTES) {
        formData.append('file', recording, 'recording.wav');
        formData.append('speaker_layout', recordedSpeakerLayout);
        if (isCallRecording) {
            formData.append('source_kind', 'call_recording');
            formData.append('participant_count', String(participantCount));
        }
    } else if (file) {
        formData.append('file', file);
    } else {
        throw new Error('Нет аудио для анализа');
    }

    formData.append('analysis_type', analysisType.value);
    formData.append('length_mode', lengthMode?.value || 'Medium');
    formData.append('transcription_mode', transcriptionMode);
    formData.append('transcribe_only', transcribeOnly);
    feedProgressStep('prepare', 'Передаём запись локальному сервису');
    return submitAudioJob(formData, (result, pending) => {
        updateAudioProgress(result, pending, transcribeOnly);
    });
}

const AUDIO_PHASE_STEPS = {
    preparing: ['prepare', 'running'],
    transcribing: ['transcribe', 'running'],
    waiting_for_speakers: ['transcribe', 'done'],
    formatting: ['format', 'running'],
    reporting: ['report', 'running'],
};

function updateAudioProgress(result, pending, transcribeOnly) {
    const progress = result.progress;
    const steps = ['prepare', 'transcribe', 'format', 'report'];
    let fallbackPhase = pending ? 'transcribing' : 'preparing';
    if (result.transcription) fallbackPhase = transcribeOnly ? 'formatting' : 'reporting';
    const [active, activeStatus] = AUDIO_PHASE_STEPS[progress?.phase] || AUDIO_PHASE_STEPS[fallbackPhase];
    const completed = result.status === 'success' ? 'done' : 'error';
    const current = steps.indexOf(active);
    const changes = {};
    for (const [index, key] of steps.entries()) {
        if (key === 'report' && transcribeOnly) continue;
        if (index < current) changes[key] = 'done';
        if (index === current) changes[key] = pending ? activeStatus : completed;
    }
    const diarization = result.metadata?.diarization_status;
    const speakers = progress?.speakers || (diarization === 'applied' ? 'done'
        : ['empty', 'failed'].includes(diarization) ? 'error' : null);
    if (speakers) changes.speakers = !pending && speakers === 'running' ? 'hidden' : speakers;
    feedProgressUpdate(changes, { id: 'prepare', text: '' });
}

async function submitAudioJob(formData, onProgress) {
    const endpoint = `${API_BASE_URL}/api/analyze_audio/jobs`;
    let response;
    try {
        response = await fetch(endpoint, { method: 'POST', body: formData });
    } catch (error) {
        throw new Error('Не удалось передать запись локальному сервису.', { cause: error });
    }
    const job = await response.json().catch(() => ({}));
    if (response.status !== 202 || typeof job.job_id !== 'string') {
        throw new Error(job.detail || `Не удалось запустить расшифровку (HTTP ${response.status}).`);
    }

    let connectionErrors = 0;
    for (;;) {
        await new Promise(resolve => setTimeout(resolve, 1000));
        try {
            response = await fetch(`${endpoint}/${encodeURIComponent(job.job_id)}`);
            connectionErrors = 0;
        } catch (error) {
            if (++connectionErrors >= 3) {
                throw new Error('Не удалось получить результат от локального сервиса.', { cause: error });
            }
            continue;
        }
        const result = await response.json().catch(() => ({}));
        onProgress?.(result, response.status === 202);
        if (response.status === 202) continue;

        if (response.ok || (response.status === 503 && result.status === 'transcribed' && result.transcription)) {
            return result;
        }
        throw new Error(result.detail || `HTTP ${response.status}`);
    }
}

function currentTranscriptExportSource(result) {
    const date = new Date();
    const localDate = [date.getFullYear(), date.getMonth() + 1, date.getDate()]
        .map(part => String(part).padStart(2, '0')).join('-');
    return result.transcription ? {
        kind: 'current',
        title: result.metadata?.original_filename || 'Расшифровка',
        date: localDate,
        transcription: result.transcription,
        segments: result.segments || [],
    } : null;
}

async function displayTranscriptionResult(result, recording) {
    if (!result.transcription?.trim()) throw new Error('Сервер вернул пустую расшифровку.');
    currentAnalysis = null;
    currentTranscription = result.transcription;
    currentAnalysisFilename = result.metadata?.original_filename || null;
    updateResultTitle();
    renderAnalysisWarnings(result.warnings);
    feedProgressDone('Расшифровка готова', result.status === 'transcribed');
    const { message, action } = renderStandaloneTranscript(result, { recording });
    action.disabled = true;

    const saved = await saveAnalysis(result);
    action.disabled = false;
    if (saved?.id && message.isConnected) {
        currentAnalysisId = saved.id;
        updateResultTitle();
        syncRecentSelection();
        if (!saved.segmentsSaved) {
            feedNote('Расшифровка сохранена. Таймкоды не удалось сохранить в историю.', 'error');
        }
    } else if (message.isConnected) {
        feedNote('Не удалось сохранить расшифровку в «Недавние».', 'error');
    }
    if (saved?.id) void loadHistory();
}

function renderStandaloneTranscript(result, { recording, historyId } = {}) {
    feedTranscriptionMeta = buildTranscriptionMeta(result.metadata || {}).text;
    feedExportSource = historyId ? { kind: 'history', id: historyId } : currentTranscriptExportSource(result);
    feedSubtitleTiming = result.subtitleTiming || (result.segments?.length ? 'exact' : 'unavailable');
    feedGlossarySuggestions = result.suggestions || [];
    const message = feedShowTranscription();
    updateChatVisibility();

    let statsAction;
    if (result.stats?.available || (historyId && feedSubtitleTiming === 'exact')) {
        statsAction = feedNode('button', 'btn btn-quiet btn-small', 'Разговор');
        statsAction.type = 'button';
        statsAction.addEventListener('click', () => {
            statsAction.remove();
            if (result.stats?.available) appendConversationStats(result.stats);
            else void feedShowStats();
        });
        feedAppend(statsAction, { reveal: false });
    }

    const action = feedNode('button', 'btn btn-primary btn-small', 'Создать отчёт');
    action.type = 'button';
    action.addEventListener('click', async () => {
        if (analysisInProgress) return;
        analysisInProgress = true;
        action.disabled = true;
        updatePrimaryActionState();
        try {
            const report = await analyzeText(result.transcription);
            if (report.status !== 'success' || !report.analysis) {
                throw new Error('Сервер не вернул отчёт.');
            }
            if (!action.isConnected) return;
            const completed = {
                ...report,
                transcription: result.transcription,
                segments: result.segments,
                stats: result.stats,
                suggestions: result.suggestions,
                subtitleTiming: feedSubtitleTiming,
                metadata: { ...result.metadata, ...report.metadata },
            };
            const title = currentAnalysisTitle;
            const transcriptId = currentAnalysisId;
            if (transcriptId) feedProgressStep('save');
            const saved = transcriptId ? await saveAnalysis(completed, transcriptId) : null;
            if (transcriptId && !saved?.id) throw new Error('Не удалось сохранить отчёт в существующей записи.');
            if (!action.isConnected) return;
            action.remove();
            statsAction?.remove();
            consumeRecordedAudio(recording);
            await displayResults(completed, recording, { saved, title });
        } catch (error) {
            if (action.isConnected) {
                feedProgressDone('Отчёт не создан', true);
                feedNote(`Не удалось создать отчёт. ${error.message}`, 'error');
                action.disabled = false;
            }
        } finally {
            analysisInProgress = false;
            updatePrimaryActionState();
        }
    });
    feedAppend(action, { reveal: false });
    return { message, action };
}

async function displayResults(result, recording, { saved, title = null } = {}) {
    if (result.status === 'transcribed') {
        await displayTranscriptionResult(result, recording);
        feedNote(`Отчёт не создан. ${result.detail}`, 'error');
        return;
    }
    currentAnalysis = result.analysis;
    currentTranscription = result.transcription || null;
    currentAnalysisId = null;
    currentAnalysisTitle = title;
    currentAnalysisFilename = result.metadata?.original_filename || null;
    resetVariants();
    updateResultTitle();
    renderAnalysisMetadata(result.metadata || {});
    renderAnalysisWarnings(result.warnings);
    const report = feedShowReport({
        analysis: result.analysis,
        transcription: result.transcription,
        metadata: result.metadata || {},
        fresh: true,
        exportSource: saved?.id && !result.segments?.length
            ? { kind: 'history', id: saved.id } : currentTranscriptExportSource(result),
        subtitleTiming: result.subtitleTiming || (result.segments?.length ? 'exact' : 'unavailable'),
        stats: result.stats || null,
        suggestions: result.suggestions || [],
    });
    showResults();

    feedProgressStep('save');
    const persisted = saved || await saveAnalysis(result);
    if (!report.isConnected) return;
    if (persisted?.id) {
        currentAnalysisId = persisted.id;
        feedProgressDone('Анализ завершён');
        if (!persisted.segmentsSaved) {
            feedNote('Отчёт сохранён. Таймкоды доступны в текущей расшифровке, но их не удалось сохранить в историю.', 'error');
        }
        updateResultTitle();
        syncRecentSelection();
        setVariantActionsEnabled(true);
        updateChatVisibility();
        void loadHistory();
    } else {
        feedProgressDone('Отчёт готов · сохранение не удалось', true);
        feedNote('Не удалось сохранить отчёт. Дополнительные материалы недоступны.', 'error');
    }
}

function buildTranscriptionMeta(metadata) {
    const engineName = metadata.transcription_engine === 'gigaam-v3-e2e-ctc-int8'
        ? 'GigaAM v3' : metadata.transcription_engine === 'gigaam-v4-e2e-ctc-int8' ? 'GigaAM v4' : metadata.transcription_engine;
    if (!engineName) return { text: '', warning: false };
    const gigaamBackend = PROCESSING_BACKEND_LABELS[metadata.gigaam_backend];
    const diarizationBackend = PROCESSING_BACKEND_LABELS[metadata.diarization_backend];
    const engine = gigaamBackend ? `${engineName} · ${gigaamBackend}` : engineName;
    const deviceLabel = diarizationBackend ? ` · Nemotron: ${diarizationBackend}` : '';

    const elapsed = Number(metadata.transcription_elapsed_seconds);
    const elapsedLabel = Number.isFinite(elapsed) ? ` · ${elapsed.toFixed(1)} сек` : '';
    const cost = Number(metadata.transcription_cost_usd);
    const costLabel = Number.isFinite(cost) && cost > 0 ? ` · $${cost.toFixed(4)}` : '';
    const speakers = Number(metadata.diarization_speakers);
    let rolesLabel = '';
    if (metadata.speaker_attribution === 'channel_based') {
        rolesLabel = ' · роли: микрофон / системный звук';
    } else if (metadata.speaker_attribution === 'diarization' || metadata.speaker_attribution === 'diarization_channels') {
        const countLabel = metadata.speaker_attribution === 'diarization_channels' ? 'собеседников' : 'говорящих';
        rolesLabel = Number.isFinite(speakers) && speakers > 0
            ? ` · ${countLabel}: ${speakers}`
            : ' · говорящие разделены';
    }
    const usedMode = metadata.transcription_used_mode;
    const fallbackReason = String(metadata.transcription_fallback_reason || '').trim();
    const firstModel = String(metadata.transcription_models_used || '').split(',')[0].trim();
    if (usedMode === 'local_fallback') {
        const reasonLabel = fallbackReason ? `: ${fallbackReason}` : '';
        return {
            text: `Облачная расшифровка недоступна${reasonLabel} Выполнено локально (${engine})${rolesLabel}${deviceLabel}${elapsedLabel}`,
            warning: true,
        };
    }
    if (usedMode === CLOUD_TRANSCRIPTION_MODE && fallbackReason && firstModel && firstModel !== engine) {
        return {
            text: `${shortModelName(firstModel)} недоступен. Использован ${shortModelName(engine)} · облако${rolesLabel}${deviceLabel}${elapsedLabel}${costLabel}`,
            warning: true,
        };
    }
    const modeLabel = usedMode === CLOUD_TRANSCRIPTION_MODE ? 'Облако' : 'Локально';
    return { text: `${modeLabel} · ${engine}${rolesLabel}${deviceLabel}${elapsedLabel}${costLabel}`, warning: false };
}

// Booleans round-trip as real booleans from /api/analyze_*, as 0/1 from the
// history endpoint, and as "true"/"false" strings through FormData.
function isMetadataFlagSet(value) {
    if (typeof value === 'string') {
        return value !== '' && value !== 'false' && value !== '0';
    }
    return Boolean(value);
}

function buildReportLabel(metadata) {
    const wordCount = Number(metadata.report_word_count);
    if (!Number.isFinite(wordCount) || wordCount <= 0) return '';
    const compressed = isMetadataFlagSet(metadata.report_was_compressed)
        ? ' · автоматически сжат'
        : '';
    const truncated = isMetadataFlagSet(metadata.report_was_truncated)
        ? ' · обрезан по лимиту токенов'
        : '';
    return ` · ${wordCount} слов${compressed}${truncated}`;
}

function renderAnalysisWarnings(warnings) {
    if (!analysisWarnings) return;
    analysisWarnings.textContent = '';
    const items = Array.isArray(warnings) ? warnings.filter(Boolean) : [];
    if (!items.length) {
        analysisWarnings.style.display = 'none';
        return;
    }
    items.forEach((warning) => {
        const item = document.createElement('div');
        item.className = 'analysis-warning';
        item.textContent = warning;
        analysisWarnings.appendChild(item);
    });
    analysisWarnings.style.display = 'grid';
}

function renderAnalysisMetadata(metadata) {
    if (!analysisMeta) return;
    const requested = metadata.analysis_model_requested;
    const used = metadata.analysis_model_used;
    const fallbackReason = metadata.analysis_model_fallback_reason;
    if (!used) {
        analysisMeta.textContent = '';
        analysisMeta.classList.remove('is-warning');
        return;
    }
    const labels = { get: (id) => shortModelName(id) };
    const reportLabel = buildReportLabel(metadata);
    const truncated = isMetadataFlagSet(metadata.report_was_truncated);
    if (fallbackReason && requested && requested !== used) {
        analysisMeta.textContent = `${labels.get(requested)} недоступна — использован ${labels.get(used)}${reportLabel}`;
        analysisMeta.classList.add('is-warning');
        return;
    }
    analysisMeta.textContent = `Модель: ${labels.get(used)}${reportLabel}`;
    analysisMeta.classList.toggle('is-warning', truncated);
}

function transcriptInProgress() {
    return analysisInProgress || callRecordingActive || document.getElementById('callRecordBtn')?.disabled;
}

function canSwitchTranscript() {
    if (!transcriptInProgress()) return true;
    showError('Дождитесь завершения анализа или записи.');
    return false;
}

function startNewTranscript() {
    if (!canSwitchTranscript()) return;
    const hasDraft = textInput.value.trim() || audioInput.files?.length || recordedBlob;
    if (hasDraft && !currentAnalysisId && !confirm('Начать новый транскрипт и очистить текущий черновик?')) return;
    clearAll();
    inputTabList.querySelector('[aria-selected="true"]').focus();
}

function clearAll() {
    if (!canSwitchTranscript()) return;
    historyDetailToken += 1;
    textInput.value = '';
    audioInput.value = '';
    fileInfo.textContent = 'Файл не выбран';
    analysisType.value = Array.from(analysisType.options).find(option => !option.disabled).value;
    syncCustomSelect(document.querySelector('[data-select-target="analysisType"]'));
    
    hideResults();
    hideError();
    
    currentAnalysis = null;
    currentTranscription = null;
    currentAnalysisId = null;
    currentAnalysisTitle = null;
    currentAnalysisFilename = null;
    syncRecentSelection();
    resetVariants();
    setVariantActionsEnabled(false);
    if (chatInput) {
        chatInput.value = '';
        chatInput.style.height = '';
    }
    updateChatVisibility();
    renderAnalysisMetadata({});
    renderAnalysisWarnings([]);

    // Reset recording state
    recordedBlob = null;
    recordedSpeakerLayout = 'mixed';
    recordedParticipantCount = null;
    const callRecordBtn = document.getElementById('callRecordBtn');
    const statusDiv = document.getElementById('recordingStatus');
    const audioPlayback = document.getElementById('audioPlayback');
    if (callRecordBtn) {
        setCallRecordButton(callRecordBtn);
        callRecordBtn.classList.remove('recording', 'loading');
        callRecordBtn.disabled = false;
    }
    if (statusDiv) statusDiv.textContent = 'Готов к записи';
    updateServiceStatus('Готов к работе');
    if (audioPlayback) {
        clearRecordingPlayback(audioPlayback);
    }

    setInputMode(DEFAULT_INPUT_MODE);
}

applyTheme(getPreferredTheme());
initNavigation();

initInputTabs();
setInputMode(DEFAULT_INPUT_MODE);

// Check API health on load
window.addEventListener('load', async () => {
    try {
        const response = await fetch(`${API_BASE_URL}/api/health`);
        if (!response.ok) {
            console.warn('Backend API may not be running');
            updateServiceStatus('Сервис не подключён');
        } else {
            void prepareGigaamOnStartup();
            void loadHistory();
            await refreshAudioDeviceLists().catch(error => {
                console.warn('Audio device refresh failed on load:', error);
            });
            updateServiceStatus('Сервис подключён');
        }
    } catch (error) {
        console.warn('Cannot connect to backend API');
        updateServiceStatus('Offline');
        showError('Внимание: Не удается подключиться к серверу. Убедитесь, что бэкенд запущен.');
    }
});
