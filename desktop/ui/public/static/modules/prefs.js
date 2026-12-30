const MICROPHONE_PREFERENCE_KEY = 'openspeek.microphone';

function loadMicrophonePreference() {
    try {
        return JSON.parse(localStorage.getItem(MICROPHONE_PREFERENCE_KEY) || 'null');
    } catch (error) {
        console.warn('Failed to read microphone preference:', error);
        return null;
    }
}

function saveMicrophonePreference(microphoneSelect) {
    const micDeviceId = microphoneSelect.value || 'default';
    const micDeviceLabel = micDeviceId === 'default' ? '' : getSelectLabel(microphoneSelect, micDeviceId) || '';
    try {
        localStorage.setItem(MICROPHONE_PREFERENCE_KEY, JSON.stringify({ micDeviceId, micDeviceLabel }));
    } catch (error) {
        console.warn('Failed to save microphone preference:', error);
    }
}

function updateServiceStatus(text) {
    if (serviceStatus) {
        serviceStatus.textContent = text;
    }
}

function cleanupEnabled() {
    return localStorage.getItem(CALL_CLEANUP_STORAGE_KEY) === 'true';
}

let processingRouteSettings = null;
let routeGeneration = 0;
async function refreshProcessingRoute() {
    const generation = ++routeGeneration;
    processingRouteSettings = null;
    updatePrimaryActionState();
    try {
        const settings = await requestSettings();
        if (generation !== routeGeneration) return;
        processingRouteSettings = settings;
    } catch {
        if (generation !== routeGeneration) return;
        processingRouteSettings = null;
    }
    updatePrimaryActionState();
}

function initMeetingSettings() {
    const group = document.getElementById('meetingOptions');
    const trigger = document.getElementById('meetingSettingsBtn');
    const panel = document.getElementById('quickSettings');
    function setOpen(open) {
        panel.hidden = !open;
        trigger.setAttribute('aria-expanded', String(open));
        if (!open) closeAllCustomSelects();
    }
    trigger.addEventListener('click', () => setOpen(panel.hidden));
    group.addEventListener('keydown', event => {
        if (event.key !== 'Escape' || event.defaultPrevented || panel.hidden) return;
        event.preventDefault();
        event.stopPropagation();
        setOpen(false);
        trigger.focus({ preventScroll: true });
    });
    function dismissOutside(event) {
        if (!panel.hidden && !group.contains(event.target)) setOpen(false);
    }
    document.addEventListener('pointerdown', dismissOutside);
    document.addEventListener('focusin', dismissOutside);
}

// Preview and submission must agree. Pasted text and TXT/MD already have a transcript.
function currentResultChoice() {
    const audioMode = currentInputMode !== 'text'
        && !(currentInputMode === 'upload' && isTextFile(selectedUploadFile));
    const transcribeOnly = audioMode && !document.getElementById('resultReport').checked;
    const allowCleanup = cleanupEnabled();
    const cleanup = audioMode && allowCleanup
        && (!transcribeOnly || document.getElementById('transcriptEdition').value === 'corrected');
    return { audioMode, transcribeOnly, allowCleanup, cleanup };
}

function routeLabel(route) {
    if (!route?.provider || !route.model) return 'выберите модель в настройках';
    return route.provider === 'ollama'
        ? 'локально · ' + route.model
        : 'облако · ' + [route.provider, route.upstream, route.model].filter(Boolean).join(' → ');
}

function renderProcessingRoute({ audioMode, transcribeOnly, cleanup }) {
    const settings = processingRouteSettings;
    const routes = [];
    if (audioMode) {
        const cloud = transcriptionModeSelect.value === CLOUD_TRANSCRIPTION_MODE;
        const localModel = settings?.local_asr === 'tinyasr' ? 'TinyASR' : 'GigaAM';
        const audio = cloud
            ? (settings ? routeLabel(settings.cloud_audio_route) : 'облако')
            : (settings ? 'локально · ' + localModel : 'локально');
        routes.push('Аудио — ' + audio);
    }
    if (!transcribeOnly || cleanup) {
        const purpose = transcribeOnly ? 'Правка' : cleanup ? 'Правка и итоги' : 'Итоги';
        routes.push(purpose + ' — ' + (settings ? routeLabel(settings.analysis_route) : 'проверим при запуске'));
    }
    if (!transcribeOnly && !analysisType.value) routes.push('Выберите шаблон итогов в настройках');
    const hint = document.getElementById('processingRoute');
    const details = document.getElementById('meetingRoute');
    const description = routes.join('\n');
    if (details.textContent !== description) details.textContent = description;
    const message = routes.join(' • ');
    if (hint.textContent !== message) hint.textContent = message;
    // Keep cloud destinations and missing configuration in sight even with settings closed.
    const localAudio = !audioMode || transcriptionModeSelect.value !== CLOUD_TRANSCRIPTION_MODE;
    const localText = (transcribeOnly && !cleanup)
        || (settings?.analysis_route?.provider === 'ollama' && settings.analysis_route.model);
    hint.hidden = Boolean(localAudio && localText && (transcribeOnly || analysisType.value));
    details.hidden = !hint.hidden;
}

function updatePrimaryActionState() {
    if (!analyzeBtn) {
        return;
    }

    let enabled = false;

    if (currentInputMode === 'text') {
        enabled = textInput.value.trim().length > 0;
    } else if (currentInputMode === 'upload') {
        enabled = Boolean(selectedUploadFile);
    } else if (currentInputMode === 'record') {
        enabled = Boolean(recordedBlob);
    }

    const choice = currentResultChoice();
    const { audioMode, transcribeOnly, allowCleanup, cleanup } = choice;
    const busy = !enabled || callRecordingActive || analysisInProgress || (audioMode && Boolean(pendingAudioJob));
    const resumeButton = document.getElementById('resumeAudioJobBtn');
    resumeButton.hidden = !pendingAudioJob || analysisInProgress;
    resumeButton.disabled = transcriptInProgress();
    const recordingPending = currentInputMode === 'record' && (callRecordingId || callRecordingPendingRead);
    document.getElementById('analysisActions').hidden = !enabled && !recordingPending && !analysisInProgress && !pendingAudioJob;
    analyzeBtn.disabled = busy || (!transcribeOnly && !analysisType.value);
    clearBtn.disabled = callRecordingActive;
    const lockedCapture = callRecordingActive || callRecordingPendingRead || Boolean(recordedBlob);
    callParticipants.hidden = currentInputMode !== 'record' || lockedCapture;
    callParticipants.disabled = transcriptInProgress() || lockedCapture;
    document.getElementById('quickSettings').disabled = analysisInProgress;
    document.getElementById('resultChoice').hidden = !audioMode;
    document.getElementById('templateGroup').hidden = transcribeOnly;
    document.getElementById('editionGroup').hidden = !transcribeOnly || !allowCleanup;
    const edition = document.getElementById('transcriptEdition');
    if (!allowCleanup && edition.value === 'corrected') {
        edition.value = 'raw';
        syncCustomSelect(edition);
    }
    document.getElementById('analyzeLabel').textContent = transcribeOnly
        ? (cleanup ? 'Расшифровать и исправить' : 'Расшифровать')
        : (audioMode ? 'Получить текст и итоги' : 'Подвести итоги');
    document.getElementById('analyzeIcon').setAttribute('href', transcribeOnly && !cleanup ? '#i-text' : '#i-sparkles');
    renderProcessingRoute(choice);
    const dictation = document.getElementById('dictationBtn');
    if (dictation) dictation.disabled = callRecordingActive || callRecordingPendingRead || analysisInProgress || dictationBusy;
    if (typeof importQueue !== 'undefined') {
        if (currentInputMode === 'upload' && importQueue.finished) {
            analyzeBtn.disabled = true;
        }
        clearBtn.disabled ||= importQueue.running;
        audioBrowseBtn.disabled = importQueue.running;
        inputTabs.forEach(tab => tab.disabled = importQueue.running);
        document.getElementById('folderScope').disabled = analysisInProgress || callRecordingActive;
        document.getElementById('newFolder').disabled = analysisInProgress || callRecordingActive;
    }
}
