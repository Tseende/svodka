const API_BASE_URL = '';
const analysisType = document.getElementById('analysisType');
const lengthMode = document.getElementById('lengthMode');
const transcriptionModeSelect = document.getElementById('transcriptionMode');
const providerPicker = document.getElementById('keyProvider');

function updateTranscriptionHint() {
    const local = transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE;
    document.getElementById('transcriptionHint').textContent = local
        ? (connectionSettings?.openrouter_configured ? 'Аудио остаётся на компьютере.' : 'Аудио остаётся на компьютере. Для Whisper подключите OpenRouter в разделе «Облачные модели».')
        : 'Аудио отправляется в OpenRouter. Ключ и модель Whisper можно настроить в разделе «Облачные модели».';
}

const actions = [
    ['saveKeyBtn', () => void saveApiKey()],
    ['showKeyToggle', toggleKeyVisibility],
    ['providerAccountBtn', () => void openProviderPage(KEY_PROVIDERS[selectedKeyProvider].url)],
    ['disconnectProviderBtn', () => void saveApiKey(true)],
    ['retrySettings', () => void loadSettings()],
    ['saveModelsBtn', () => void saveSettingGroup('models')],
    ['saveWhisperBtn', () => void saveSettingGroup('whisper')],
    ['saveTranscriptionBtn', () => void saveSettingGroup('transcription')],
    ['chooseRecordingFolder', () => void updateRecordingFolder('choose_recording_folder')],
    ['clearRecordingFolder', () => void updateRecordingFolder('clear_recording_folder')],
];
for (const [id, handler] of actions) {
    document.getElementById(id).addEventListener('click', handler);
}
providerPicker.addEventListener('change', () => selectKeyProvider(providerPicker.value));
document.getElementById('providerKeyInput').addEventListener('input', ({ currentTarget }) => {
    if (currentTarget.value.trim()) keyDrafts.set(selectedKeyProvider, currentTarget.value);
    else keyDrafts.delete(selectedKeyProvider);
    setSettingsFeedback('settingsHint', '');
    syncSettingsActions();
});
for (const [group, { hint, section }] of Object.entries(settingsGroups)) {
    document.getElementById(section).addEventListener('change', () => {
        if (group === 'transcription') updateTranscriptionHint();
        if (connectionSettings && !savingSettings) setSettingsFeedback(hint, '');
        syncSettingsActions();
    });
}

function syncTranscriptionPreference() {
    const draft = transcriptionModeSelect.value;
    const changed = savedValues.has(transcriptionModeSelect.id) && savedValues.get(transcriptionModeSelect.id) !== draft;
    restoreAnalysisPreference(transcriptionModeSelect, TRANSCRIPTION_MODE_STORAGE_KEY);
    savedValues.set(transcriptionModeSelect.id, transcriptionModeSelect.value);
    if (changed) transcriptionModeSelect.value = draft;
    syncCustomSelect(transcriptionModeSelect);
    updateTranscriptionHint();
    renderConnectionRouting();
    syncSettingsActions();
}

restoreAnalysisPreference(lengthMode, REPORT_LENGTH_STORAGE_KEY);
lengthMode.addEventListener('change', () => localStorage.setItem(REPORT_LENGTH_STORAGE_KEY, lengthMode.value));
window.addEventListener('storage', event => {
    if (event.key === REPORT_LENGTH_STORAGE_KEY || event.key === null) {
        restoreAnalysisPreference(lengthMode, REPORT_LENGTH_STORAGE_KEY);
        syncCustomSelect(lengthMode);
    }
    if (event.key === TRANSCRIPTION_MODE_STORAGE_KEY || event.key === null) syncTranscriptionPreference();
});

const cleanup = document.getElementById('callTranscriptCleanup');
const setCleanupChecked = initSettingsSwitch(cleanup);
initThemeSettings();
applyTheme(getPreferredTheme());
initSettingsWorkspace();
syncTranscriptionPreference();
initCustomSelects();
const participantSelect = document.getElementById('callParticipantCount');
participantSelect.value = String(loadCallParticipantCount());
syncCustomSelect(participantSelect);
participantSelect.addEventListener('change', () => saveCallParticipantCount(participantSelect.value));

const refreshReportTypeVisibility = initReportTypeVisibility(analysisType);
initReportTemplateEditor();
void loadSettings();
void updateRecordingFolder();
