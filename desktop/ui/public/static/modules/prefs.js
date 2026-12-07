function loadAudioPreferences() {
    try {
        const raw = localStorage.getItem(AUDIO_PREFS_STORAGE_KEY);
        return raw ? JSON.parse(raw) : {};
    } catch (error) {
        console.warn('Failed to load audio preferences:', error);
        return {};
    }
}

const AUDIO_PREFS_STORAGE_KEY = 'openspeek.audioPreferences';
const MICROPHONE_PREFERENCE_KEY = 'openspeek.microphone';
const CLOUD_TRANSCRIPTION_CONSENT_KEY = 'openspeek.cloudTranscriptionConsent';
const DEFAULT_CALL_PARTICIPANTS = 2;
const MAX_CALL_PARTICIPANTS = 10;

function loadCallParticipantCount() {
    const value = Number(loadAudioPreferences().participantCount);
    if (!Number.isInteger(value) || value < DEFAULT_CALL_PARTICIPANTS) {
        return DEFAULT_CALL_PARTICIPANTS;
    }
    return Math.min(value, MAX_CALL_PARTICIPANTS);
}

function saveCallParticipantCount(value) {
    const count = Number(value);
    if (!Number.isInteger(count) || count < DEFAULT_CALL_PARTICIPANTS) {
        return;
    }
    const prefs = {
        ...loadAudioPreferences(),
        participantCount: Math.min(count, MAX_CALL_PARTICIPANTS),
    };
    try {
        localStorage.setItem(AUDIO_PREFS_STORAGE_KEY, JSON.stringify(prefs));
    } catch (error) {
        console.warn('Failed to persist call participant count:', error);
    }
}

function hasCloudTranscriptionConsent() {
    try {
        return localStorage.getItem(CLOUD_TRANSCRIPTION_CONSENT_KEY) === 'accepted';
    } catch (_) {
        return false;
    }
}

function ensureCloudTranscriptionConsent() {
    if (hasCloudTranscriptionConsent()) {
        return true;
    }

    const accepted = window.confirm(
        'Для облачной расшифровки аудио отправляется в OpenRouter. Продолжить?'
    );
    if (accepted) {
        try {
            localStorage.setItem(CLOUD_TRANSCRIPTION_CONSENT_KEY, 'accepted');
        } catch (_) {}
    }
    return accepted;
}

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

    const busy = !enabled || callRecordingActive || analysisInProgress;
    analyzeBtn.disabled = busy || !analysisType.value;
    clearBtn.disabled = callRecordingActive;
    const audioMode = currentInputMode !== 'text'
        && !(currentInputMode === 'upload' && isTextFile(selectedUploadFile));
    transcribeOnlyBtn.hidden = !audioMode;
    transcribeOnlyBtn.disabled = busy;
}
