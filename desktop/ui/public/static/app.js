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
let selectedUploadFile = null;
const audioBrowseBtn = document.getElementById('audioBrowseBtn');
const fileInfo = document.getElementById('fileInfo');
const analysisType = document.getElementById('analysisType');
const lengthMode = document.getElementById('lengthMode');
const analyzeBtn = document.getElementById('analyzeBtn');
const transcriptionModeSelect = document.getElementById('transcriptionMode');
const gigaamSetup = document.getElementById('gigaamSetup');
const gigaamSetupMessage = document.getElementById('gigaamSetupMessage');
const gigaamSetupProgress = document.getElementById('gigaamSetupProgress');
const retryGigaamSetup = document.getElementById('retryGigaamSetup');
let gigaamPreparationInProgress = false;
let selectedLocalAsr = "gigaam";
let analysisInProgress = false;
let analysisWaitController = null;
let pendingAudioJob = null;
const AUDIO_JOB_ENDPOINT = `${API_BASE_URL}/api/analyze_audio/jobs`;

function requestTimeoutSignal(milliseconds) {
    if (typeof AbortSignal.timeout === 'function') return AbortSignal.timeout(milliseconds);
    const controller = new AbortController();
    setTimeout(() => controller.abort(new Error('Истекло время ожидания ответа.')), milliseconds);
    return controller.signal;
}

function startAnalysisWait(timeout) {
    const controller = new AbortController();
    const button = document.getElementById('stopWaitingBtn');
    analysisWaitController = controller;
    button.hidden = false;
    const timer = setTimeout(() => controller.abort(new Error('Истекло время ожидания обработки.')), timeout);
    return {
        signal: controller.signal,
        finish() {
            clearTimeout(timer);
            analysisWaitController = null;
            button.hidden = true;
        },
    };
}

function renderGigaamSetup({ state, downloaded_bytes, total_bytes, message }) {
    const visible = transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE
        && (state === 'downloading' || state === 'error');
    gigaamSetup.hidden = !visible;
    if (!visible) return;

    retryGigaamSetup.hidden = state !== 'error';
    gigaamSetupProgress.hidden = state !== 'downloading';
    let text = message || 'Не удалось подготовить GigaAM.';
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
    }
    if (gigaamSetupMessage.textContent !== text) gigaamSetupMessage.textContent = text;
}

async function prepareGigaamOnStartup() {
    if (gigaamPreparationInProgress || transcriptionModeSelect.value !== LOCAL_TRANSCRIPTION_MODE) return;
    gigaamPreparationInProgress = true;
    try {
        const responseSettings = await fetch(`${API_BASE_URL}/api/settings`, {cache:'no-store', signal:AbortSignal.timeout(10000)});
        if (!responseSettings.ok) throw new Error('Local settings unavailable');
        const {settings} = await responseSettings.json();
        selectedLocalAsr = settings?.local_asr || 'gigaam';
        transcriptionModeSelect.querySelector('option[value="local"]').textContent = selectedLocalAsr === 'tinyasr' ? 'TinyASR' : 'GigaAM';
        renderCustomSelectOptions(transcriptionModeSelect);
        if (selectedLocalAsr === 'tinyasr') {
            gigaamSetup.hidden = true;
            return; // TinyASR is installed explicitly from Settings; do not download GigaAM.
        }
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
window.addEventListener('focus', () => void prepareGigaamOnStartup());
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
        if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); sendChatMessage(); }
    });
}

function bindDesktopActions() {
    const actions = [
        ['callRecordBtn', () => void toggleCallRecording()],
        ['importMeeting', () => {
            if (!canSwitchTranscript()) return;
            if (workspace.classList.contains('has-results')) startNewTranscript();
            if (!workspace.classList.contains('has-results') && setInputMode('upload') !== false) audioInput.click();
        }],
        ['backToQueue', () => {
            if (!canSwitchTranscript()) return;
            historyDetailToken++;
            currentAnalysisId = null;
            hideResults();
            syncRecentSelection();
            setInputMode('upload');
        }],
        ['analyzeBtn', () => {
            const { transcribeOnly, cleanup } = currentResultChoice();
            void startAnalysis(transcribeOnly, undefined, cleanup);
        }],
        ['dictationBtn', () => void toggleNativeDictation(false)],
        ['stopWaitingBtn', () => analysisWaitController?.abort(new Error('Ожидание остановлено.'))],
        ['resumeAudioJobBtn', () => {
            if (pendingAudioJob && canSwitchTranscript()) void runAnalysis(pendingAudioJob);
        }],
        ['clearBtn', () => {
            if ((callRecordingId || recordedBlob || callRecordingPendingRead) && !confirm('Очистить форму? Сохранённая запись останется в разделе «Незавершённые записи».')) return;
            clearAll();
        }],
        ['newTranscript', () => startNewTranscript()],
        ['toggleTheme', () => setThemePreference(resolveTheme(getPreferredTheme()) === 'light' ? 'dark' : 'light')],
        ['openSettings', () => void openSettingsWindow()],
    ];
    for (const [id, handler] of actions) {
        document.getElementById(id)?.addEventListener('click', handler);
    }
}

bindDesktopActions();

audioInput.addEventListener('change', handleFileSelect);
document.getElementById('resultChoice').addEventListener('change', updatePrimaryActionState);
document.getElementById('transcriptEdition').addEventListener('change', updatePrimaryActionState);
analysisType.addEventListener('change', updatePrimaryActionState);
if (audioBrowseBtn) {
    audioBrowseBtn.addEventListener('click', () => audioInput.click());
}
const microphoneSelect = document.getElementById('microphoneSelect');
microphoneSelect.addEventListener('change', () => saveMicrophonePreference(microphoneSelect));
window.addEventListener('storage', event => {
    if (event.key === MICROPHONE_PREFERENCE_KEY || event.key === null) syncSavedMicrophone();
});
initCustomSelects();
initMeetingSettings();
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
window.addEventListener('storage', event => {
    if (event.key === CALL_CLEANUP_STORAGE_KEY || event.key === TRANSCRIPTION_MODE_STORAGE_KEY || event.key === null) {
        updatePrimaryActionState();
        void refreshProcessingRoute();
    }
});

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
    } else {
        label = 'Запись звонка';
    }
    const sub = [
        getSelectLabel(analysisType, analysisType.value),
        analysisType.value.startsWith('Custom-') ? '' : HistoryUtils.lengthLabel(lengthMode?.value),
    ].filter(Boolean).join(' · ');
    return { label, sub };
}

async function startAnalysis(transcribeOnly = false, mode = currentInputMode, cleanup = cleanupEnabled()) {
    if (analysisInProgress) return;
    hideError();
    if (!transcribeOnly && !analysisType.value) {
        showError('Создайте шаблон итогов в настройках.');
        return;
    }

    const text = textInput.value.trim();

    let valid = false;
    if (mode === 'text') {
        valid = text.length > 0;
        if (!valid) {
            showError('Введите текст встречи или переключитесь на файл или запись.');
            return;
        }
    } else if (mode === 'upload') {
        valid = Boolean(selectedUploadFile);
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

    if (mode === 'upload' && importQueue.active) return importQueue.run(transcribeOnly, undefined, cleanup);

    // A text file goes through the same path as pasted text: no transcription.
    const uploadedFile = mode === 'upload' ? selectedUploadFile : null;
    const uploadedTextFile = isTextFile(uploadedFile);
    const recording = mode === 'record' ? recordedBlob : null;
    const textAnalysis = mode === 'text' || uploadedTextFile;
    if (!textAnalysis && pendingAudioJob) {
        showError('Вернитесь к текущей обработке аудио.');
        return;
    }

    await runAnalysis({
        source: describeAnalysisInput(mode, text, uploadedFile),
        transcribeOnly,
        cleanup,
        recording,
        uploadedFile,
        textAnalysis,
        text,
    });
}

async function runAnalysis({ id, source, transcribeOnly, cleanup, recording, uploadedFile, textAnalysis, text, draftId, retryFields }) {
    if (analysisInProgress || recoveryDeleting) return;
    let wait;
    let result;
    hideError();
    analysisInProgress = true;
    updatePrimaryActionState();

    try {
        // Keep the current transcript and unsent chat intact if cloud recovery is declined.
        if (!id && retryFields?.get('transcription_mode') === CLOUD_TRANSCRIPTION_MODE) {
            try {
                await authorizeCloudAudio(retryFields);
            } catch (error) {
                if (error.name !== 'ConsentCancelled') showError(error.message);
                return;
            }
        }
        feedStart(source.label, transcribeOnly ? 'Расшифровка аудио' : source.sub);
        if (textAnalysis) {
            wait = startAnalysisWait(480_000);
            result = await analyzeText(text, uploadedFile, wait.signal);
            if (uploadedFile) {
                result.metadata = { ...(result.metadata || {}), original_filename: uploadedFile.name };
            }
        } else {
            startAudioProgress(transcribeOnly);
            if (!id) {
                draftId ||= recording ? callRecordingId : null;
                id = retryFields ? await submitAudioJob(retryFields, draftId)
                    : await analyzeAudio(transcribeOnly, { recording, file: uploadedFile, cleanup });
                pendingAudioJob = { id, source, transcribeOnly, cleanup, recording, uploadedFile, draftId };
                if (draftId) void loadRecoveryDrafts();
            }
            wait = startAnalysisWait(3_600_000);
            result = await pollAudioJob(id, wait.signal, (snapshot, processing) => {
                if (!processing) pendingAudioJob = null;
                updateAudioProgress(snapshot, processing, transcribeOnly);
            });
        }
        
        if (result && ['success', 'transcribed'].includes(result.status)) {

            // Audio playback is session-local. A recovered history checkpoint
            // never adopts a blob from another meeting.
            if (recording || (uploadedFile && !textAnalysis)) meetingPlayer.attach(recording || uploadedFile);
            else if (result.metadata?.playback) meetingPlayer.restore(result.history_id,null,true);
            if (result.history_id) {
                consumeRecordedAudio(recording);
                // A successful checkpoint owns the result. A repeated click must use the
                // draft's explicit retry path, even if recovery started from the sidebar.
                if (draftId && callRecordingId === draftId) consumeRecordedAudio(recordedBlob);
            }
            if (transcribeOnly) await displayTranscriptionResult(result, recording);
            else {
                if (result.status === 'success') consumeRecordedAudio(recording);
                await displayResults(result, recording);
            }
        } else {
            throw new Error('Неожиданный ответ от сервера');
        }
        
    } catch (error) {
        if (error.httpStatus === 404 && id) {
            pendingAudioJob = null;
            feedFail('Эта задача больше не выполняется. Проверьте незавершённые записи и «Недавние».');
            await Promise.all([loadRecoveryDrafts(draftId), loadHistory()]);
            return;
        }
        if (id && pendingAudioJob?.id === id) {
            feedProgressDone(wait?.signal.aborted ? 'Ожидание остановлено' : 'Связь с сервисом прервана');
            feedNote('К этой обработке можно вернуться кнопкой «Вернуться к обработке».');
            return;
        }
        const message = wait?.signal.aborted ? wait.signal.reason.message
            : `Ошибка ${transcribeOnly ? 'расшифровки' : 'анализа'}: ${error.message || 'Неизвестная ошибка'}`;
        // The composer is otherwise hidden behind the failed result. Keep the
        // original input available for retry, including when consent was declined.
        const sourceMode = uploadedFile && uploadedFile === selectedUploadFile ? 'upload'
            : recording && recordedBlob === recording ? 'record'
            : textAnalysis && !uploadedFile ? 'text' : null;
        if (!result && sourceMode) {
            hideResults();
            setInputMode(sourceMode);
            if (error.name !== 'ConsentCancelled') showError(message);
            if (sourceMode === 'text') textInput.focus({ preventScroll: true });
            return;
        }
        console.error('Analysis error:', error);
        feedFail(message);
    } finally {
        wait?.finish();
        analysisInProgress = false;
        updatePrimaryActionState();
        if (draftId) void loadRecoveryDrafts(draftId);
    }
}

async function analyzeText(text, file = null, signal) {
    if (!analysisType.value) throw new Error('Создайте шаблон итогов в настройках.');
    feedProgressStart([
        ['prepare', file ? 'Чтение файла' : 'Подготовка текста'],
        ['report', 'Подготовка отчёта'],
        ['save', 'Сохранение в «Недавние»'],
    ], 'prepare');
    if (file) {
        try {
            text = (await file.text()).trim();
        } catch (error) {
            throw new Error('Не удалось прочитать файл.', { cause: error });
        }
        if (!text) throw new Error('Файл пустой: в нём нет текста для анализа.');
    }

    const formData = new FormData();
    formData.append('text', text);
    formData.append('analysis_type', analysisType.value);
    formData.append('length_mode', lengthMode?.value || 'Medium');
    
    const route = await confirmTextDestination('Отправить текст встречи для создания отчёта?');
    if (signal?.aborted) throw signal.reason;
    formData.append('confirmed_text_route', JSON.stringify(route));

    feedProgressStep('report');
    const response = await fetch(`${API_BASE_URL}/api/analyze_text`, {
        method: 'POST',
        body: formData,
        signal,
    });
    
    if (!response.ok) {
        const errorData = await response.json().catch(() => ({}));
        throw new Error(errorData.detail || `HTTP ${response.status}`);
    }
    
    const result = await response.json();
    if (result.status !== 'success' || !result.analysis) throw new Error('Сервер не вернул отчёт.');
    return result;
}

function startAudioProgress(transcribeOnly) {
    const steps = [
        ['prepare', 'Подготовка аудио'],
        ['transcribe', 'Распознавание речи'],
        ['speakers', 'Разделение говорящих', true],
        ['format', 'Подготовка расшифровки'],
    ];
    if (!transcribeOnly) steps.push(['report', 'Подготовка отчёта'], ['save', 'Сохранение в «Недавние»']);
    feedProgressStart(steps, 'prepare');
}

async function analyzeAudio(transcribeOnly, { recording, file, cleanup = cleanupEnabled() }) {
    const transcriptionMode = transcriptionModeSelect.value;
    const isCallRecording = recording?.size >= MIN_RECORDING_BYTES;
    const formData = new FormData();
    
    if (typeof meetingLibrary !== 'undefined') {
        const folder = isCallRecording ? meetingLibrary.callFolder : meetingLibrary.folder;
        if (folder) formData.set('folder_id',folder);
    }
    if (isCallRecording) {
        formData.append('file', recording, 'recording.wav');
        formData.append('speaker_layout', recordedSpeakerLayout);
        formData.append('source_kind', 'call_recording');
        formData.append('participant_count', String(recordedParticipantCount ?? DEFAULT_CALL_PARTICIPANTS));
    } else if (file) {
        formData.append('file', file);
    } else {
        throw new Error('Нет аудио для анализа');
    }

    formData.append('analysis_type', analysisType.value);
    formData.append('length_mode', lengthMode?.value || 'Medium');
    formData.append('transcription_mode', transcriptionMode);
    formData.append('transcribe_only', transcribeOnly);
    formData.append('cleanup_transcript', String(cleanup));
    if (transcriptionMode === CLOUD_TRANSCRIPTION_MODE) await authorizeCloudAudio(formData);
    if (!transcribeOnly || cleanup) {
        const purpose = !transcribeOnly && cleanup ? 'Отправить текст расшифровки для правки и создания отчёта?' : !transcribeOnly ? 'Отправить текст расшифровки для создания отчёта?' : 'Отправить текст расшифровки для правки?';
        formData.append('confirmed_text_route', JSON.stringify(await confirmTextDestination(purpose)));
    }
    feedProgressStep('prepare', 'Передаём запись локальному сервису');
    return submitAudioJob(formData, isCallRecording ? callRecordingId : null);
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

async function submitAudioJob(formData, recordingId, signal) {
    let response;
    try {
        if (recordingId) {
            const fields = Object.fromEntries([...formData].filter(([key]) => key !== 'file'));
            response = await fetch(`${API_BASE_URL}/api/recording/${encodeURIComponent(recordingId)}/jobs`, {
                method: 'POST', signal,
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify(fields),
            });
        }
        if (!recordingId) {
            response = await fetch(AUDIO_JOB_ENDPOINT, { method: 'POST', body: formData, signal });
        }
    } catch (error) {
        if (signal?.aborted) throw signal.reason;
        throw new Error('Не удалось передать запись локальному сервису.', { cause: error });
    }
    const job = await response.json().catch(() => ({}));
    if (response.status !== 202 || typeof job.job_id !== 'string') {
        throw new Error(job.detail || `Не удалось запустить расшифровку (HTTP ${response.status}).`);
    }
    return job.job_id;
}

async function pollAudioJob(id, signal, onProgress) {
    let connectionErrors = 0;
    for (;;) {
        if (signal.aborted) throw signal.reason;
        let response;
        let result;
        try {
            response = await fetch(`${AUDIO_JOB_ENDPOINT}/${encodeURIComponent(id)}`, { signal });
            result = await response.json().catch(error => {
                if (response.status === 404) return {};
                throw error;
            });
            connectionErrors = 0;
        } catch (error) {
            if (signal.aborted) throw signal.reason;
            if (++connectionErrors >= 3) {
                throw new Error('Не удалось получить результат от локального сервиса.', { cause: error });
            }
        }
        if (signal.aborted) throw signal.reason;
        if (result) {
            const processing = response.status === 202;
            onProgress?.(result, processing);
            if (!processing) {
                if (response.ok || (response.status === 503 && result.status === 'transcribed' && result.transcription)) {
                    return result;
                }
                throw Object.assign(new Error(result.detail || `HTTP ${response.status}`), { httpStatus: response.status });
            }
        }
        await new Promise(resolve => setTimeout(resolve, 1000));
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
    renderAnalysisWarnings(result.warnings, result.metadata);
    feedProgressDone('Расшифровка готова', result.status === 'transcribed');
    const { message, action } = renderStandaloneTranscript(result, { recording, historyId: result.history_id });
    action.disabled = true;
    const saved = result.history_id ? { id: result.history_id, segmentsSaved: true } : await saveAnalysis(result);
    action.disabled = (result.report_status || result.metadata?.report_status) === 'pending';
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
    if (typeof transcriptReview !== 'undefined') transcriptReview.set(result.metadata || {},historyId);
    const message = feedShowTranscription();
    selectStandaloneTranscriptView();
    updateChatVisibility();

    let statsAction;
    if (result.stats?.available || (historyId && feedSubtitleTiming === 'exact')) {
        statsAction = feedNode('button', 'btn btn-quiet btn-small transcript-action', 'Разговор');
        statsAction.type = 'button';
        statsAction.addEventListener('click', () => {
            statsAction.remove();
            if (result.stats?.available) appendConversationStats(result.stats);
            else void feedShowStats();
        });
        message.querySelector('.msg-tools').append(statsAction);
    }

    const reportStatus = result.report_status || result.metadata?.report_status;
    const pending = reportStatus === 'pending';
    const panel = feedNode('div', 'transcript-action report-controls');
    const notice = feedNode('div', 'report-notice');
    notice.role = 'status';
    const heading = feedNode('strong');
    const detail = feedNode('span');
    notice.append(heading, detail);
    notice.hidden = true;
    const action = feedNode('button', 'btn btn-primary btn-small transcript-action', 'Создать отчёт');
    const refresh = feedNode('button', 'btn btn-quiet btn-small', 'Обновить статус');
    refresh.type = 'button';
    refresh.hidden = true;
    refresh.addEventListener('click', () => void loadAnalysisDetail(historyId, true));
    panel.append(notice, action, refresh);

    function showReportIssue(reason, allowRefresh = false) {
        heading.textContent = historyId || currentAnalysisId
            ? 'Расшифровка сохранена' : 'Отчёт не создан';
        detail.textContent = reason;
        notice.hidden = false;
        action.textContent = 'Повторить отчёт';
        refresh.hidden = !historyId || !allowRefresh;
    }

    if (reportStatus === 'failed') {
        const code = result.report_error_code || result.metadata?.report_error_code;
        const reason = { route_changed: 'Подключение для отчёта изменилось.',
            provider_unavailable: 'Отчёт не готов. Провайдер не ответил.',
            timeout: 'Время ожидания отчёта истекло.', interrupted: 'Создание отчёта прервано.' }[code];
        showReportIssue(result.report_error_message || reason || result.metadata?.report_error_message || 'Не удалось создать отчёт. Проверьте подключение.');
    } else if (pending) {
        heading.textContent = 'Формируем отчёт…';
        detail.textContent = 'Расшифровка уже сохранена.';
        notice.hidden = false;
        action.hidden = action.disabled = true;
        refresh.hidden = !historyId;
    }
    action.type = 'button';
    action.addEventListener('click', async () => {
        if (analysisInProgress) return;
        const wait = startAnalysisWait(480_000);
        analysisInProgress = true;
        action.disabled = true;
        const previousLabel = action.textContent;
        const hadRefresh = !refresh.hidden;
        refresh.hidden = true;
        action.textContent = 'Формируем отчёт…';
        updatePrimaryActionState();
        try {
            const transcriptId = historyId || currentAnalysisId;
            const report = transcriptId
                ? await requestSavedReport(transcriptId, wait.signal)
                : await analyzeText(result.transcription, null, wait.signal);
            if (report.status !== 'success' || !report.analysis) {
                throw new Error('Сервер не вернул отчёт.');
            }
            if (!action.isConnected) return;
            const completed = {
                ...report,
                transcription: result.transcription,
                segments: result.segments,
                stats: result.stats,
                subtitleTiming: feedSubtitleTiming,
                metadata: { ...result.metadata, ...report.metadata },
            };
            const title = currentAnalysisTitle;
            const saved = transcriptId ? { id: transcriptId, segmentsSaved: true } : null;
            if (!action.isConnected) return;
            panel.remove();
            statsAction?.remove();
            consumeRecordedAudio(recording);
            await displayResults(completed, recording, { saved, title });
        } catch (error) {
            if (action.isConnected) {
                action.disabled = false;
                if (error.name === 'ConsentCancelled') {
                    action.textContent = previousLabel;
                    refresh.hidden = !hadRefresh;
                    return;
                }
                feedProgressDone('Отчёт не создан', true);
                showReportIssue(error.message, true);
            }
        } finally {
            wait.finish();
            analysisInProgress = false;
            updatePrimaryActionState();
        }
    });
    if (pending || reportStatus === 'failed') message.before(panel);
    else feedAppend(panel, { reveal: false });
    return { message, action };
}

async function displayResults(result, recording, { saved, title = null } = {}) {
    if (result.status === 'transcribed') {
        await displayTranscriptionResult(result, recording);
        if (!result.report_status && !result.metadata?.report_status) feedNote('Отчёт не создан.', 'error');
        return;
    }
    saved ||= result.history_id ? { id: result.history_id, segmentsSaved: true } : null;
    currentAnalysis = result.analysis;
    currentTranscription = result.transcription || null;
    currentAnalysisId = null;
    currentAnalysisTitle = title;
    currentAnalysisFilename = result.metadata?.original_filename || null;
    resetVariants();
    updateResultTitle();
    renderAnalysisMetadata(result.metadata || {});
    renderAnalysisWarnings(result.warnings, result.metadata);
    const report = feedShowReport({
        analysis: result.analysis,
        transcription: result.transcription,
        metadata: result.metadata || {},
        fresh: true,
        exportSource: saved?.id
            ? { kind: 'history', id: saved.id } : currentTranscriptExportSource(result),
        subtitleTiming: result.subtitleTiming || (result.segments?.length ? 'exact' : 'unavailable'),
        stats: result.stats || null,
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
        ? 'GigaAM v3' : metadata.transcription_engine === 'gigaam-v4-e2e-ctc-int8' ? 'GigaAM v4' : metadata.transcription_engine === 'tinyasr-en-ru-uk-int4' ? 'TinyASR INT4' : metadata.transcription_engine;
    if (!engineName) return { text: '', warning: false };
    const gigaamBackend = PROCESSING_BACKEND_LABELS[metadata.gigaam_backend];
    const diarizationBackend = PROCESSING_BACKEND_LABELS[metadata.diarization_backend];
    const engine = gigaamBackend ? `${engineName} · ${gigaamBackend}` : engineName;
    const deviceLabel = diarizationBackend ? ` · Nemotron: ${diarizationBackend}` : '';

    const elapsed = Number(metadata.transcription_elapsed_seconds ?? NaN);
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

function renderAnalysisWarnings(warnings, metadata) {
    if (!analysisWarnings) return;
    analysisWarnings.textContent = '';
    const items = Array.isArray(warnings) ? warnings.filter(Boolean) : [];
    if (isMetadataFlagSet(metadata?.capture_partial)) {
        const warning = 'Запись созвона завершилась досрочно. Часть разговора могла не попасть в аудиофайл.';
        if (!items.includes(warning)) items.push(warning);
    }
    if (isMetadataFlagSet(metadata?.transcription_partial)) {
        const warning = 'Часть аудио не удалось расшифровать. Доступный текст сохранён.';
        if (!items.includes(warning)) items.push(warning);
    }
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
    let route = metadata.text_route || metadata.report_route;
    if (typeof route === 'string') {
        try { route = JSON.parse(route); } catch { route = null; }
    }
    const destination = route && [route.provider, route.upstream].filter(Boolean).join(' → ');
    analysisMeta.textContent = `Модель: ${labels.get(used)}${destination ? ' · ' + destination : ''}${reportLabel}`;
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
    const hasDraft = textInput.value.trim() || selectedUploadFile || recordedBlob || callRecordingPendingRead;
    if ((callRecordingPendingRead || (hasDraft && !currentAnalysisId)) && !confirm('Начать новую встречу и очистить форму? Сохранённая запись останется в разделе «Незавершённые записи».')) return;
    clearAll();
    inputTabList.querySelector('[aria-selected="true"]').focus();
    return true;
}

function clearAll() {
    if (!canSwitchTranscript()) return;
    meetingLibrary.setDestination('');
    historyDetailToken += 1;
    textInput.value = '';
    audioInput.value = '';
    selectedUploadFile = null;
    if (typeof importQueue !== 'undefined') importQueue.clear();
    fileInfo.textContent = '';
    document.getElementById('resultText').checked = true;
    const edition = document.getElementById('transcriptEdition');
    edition.value = 'raw';
    syncCustomSelect(edition);
    analysisType.value = Array.from(analysisType.options).find(option => !option.disabled)?.value ?? '';
    syncCustomSelect(analysisType);
    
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
    clearChatDraft();
    updateChatVisibility();
    renderAnalysisMetadata({});
    renderAnalysisWarnings([]);

    // Reset recording state
    // Clearing the form is not consent to erase a durable meeting or its linked history.
    callRecordingId = null;
    callRecordingPendingRead = false;
    recordedBlob = null;
    recordedSpeakerLayout = 'mixed';
    recordedParticipantCount = null;
    resetCallParticipantCount();
    const callRecordBtn = document.getElementById('callRecordBtn');
    const statusDiv = document.getElementById('recordingStatus');
    const audioPlayback = document.getElementById('audioPlayback');
    if (callRecordBtn) {
        callRecordBtn.disabled = false;
    }
    if (statusDiv) statusDiv.textContent = '';
    updateServiceStatus('Готов к работе');
    if (audioPlayback) {
        clearRecordingPlayback(audioPlayback);
    }
    callVoice.reset();

    setInputMode(DEFAULT_INPUT_MODE);
}

applyTheme(getPreferredTheme());
initNavigation();

initInputTabs();
setInputMode(DEFAULT_INPUT_MODE);

window.addEventListener('focus', () => void refreshProcessingRoute());

// Report failures visibly and retry the entire local connection, not just the list.
let serviceReady = false;
let serviceChecking = false;
async function checkLocalService() {
    if (serviceChecking) return;
    serviceChecking = true;
    const wasReady = serviceReady;
    try {
        const response = await fetch(`${API_BASE_URL}/api/health`);
        if (!response.ok) throw new Error('Local service unavailable');
        const health = await response.json();
        if (!health.cloud_transcription_available && transcriptionModeSelect.value === CLOUD_TRANSCRIPTION_MODE) {
            transcriptionModeSelect.value = LOCAL_TRANSCRIPTION_MODE;
            localStorage.setItem(TRANSCRIPTION_MODE_STORAGE_KEY, LOCAL_TRANSCRIPTION_MODE);
        }
        serviceReady = true;
        void loadRecoveryDrafts();
        void refreshProcessingRoute();
        void prepareGigaamOnStartup();
        if (!wasReady && typeof meetingLibrary !== 'undefined') {
            try { await meetingLibrary.refresh(); } catch { void loadHistory(); }
        } else void loadHistory();
        await refreshAudioDeviceLists().catch(error => {
            console.warn('Audio device refresh failed on load:', error);
        });
        updateServiceStatus('Сервис подключён');
    } catch (error) {
        console.warn('Cannot connect to backend API');
        serviceReady = false;
        updateServiceStatus('Сервис не подключён');
        renderHistoryLoadStatus('Локальный сервис не отвечает. Повторите подключение.');
    } finally { serviceChecking = false; }
}
window.addEventListener('load', () => void checkLocalService());
