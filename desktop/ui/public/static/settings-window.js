const API_BASE_URL = '';
const analysisType = document.getElementById('analysisType');
const lengthMode = document.getElementById('lengthMode');
const transcriptionModeSelect = document.getElementById('transcriptionMode');

function updateTranscriptionHint() {
    const local = transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE;
    document.getElementById('cloudTranscriptionField').hidden = local;
    document.getElementById('localTranscriptionField').hidden = !local;
    document.getElementById('transcriptionHint').textContent = local
        ? 'Аудио остаётся на компьютере. При первом запуске скачивается модель GigaAM (около 245 МБ).'
        : 'Аудио отправляется в OpenRouter. Для этого нужен ключ из раздела «Подключение».';
}

const actions = [
    ['saveKeyBtn', () => void saveApiKey()],
    ['showKeyToggle', toggleKeyVisibility],
    ['providerAccountBtn', () => void openProviderPage(KEY_PROVIDERS[selectedKeyProvider].url)],
    ['removeDeepseekBtn', () => void saveApiKey(true)],
    ['retrySettings', () => void loadSettings()],
    ['saveModelsBtn', () => void saveSettingGroup('models')],
    ['saveTranscriptionBtn', () => void saveSettingGroup('transcription')],
    ['chooseRecordingFolder', () => void updateRecordingFolder('choose_recording_folder')],
    ['clearRecordingFolder', () => void updateRecordingFolder('clear_recording_folder')],
];
for (const [id, handler] of actions) {
    document.getElementById(id).addEventListener('click', handler);
}
for (const input of document.querySelectorAll('input[name="keyProvider"]')) {
    input.addEventListener('change', () => selectKeyProvider(input.value));
}
document.getElementById('providerKeyInput').addEventListener('input', ({ currentTarget }) => {
    if (currentTarget.value.trim()) keyDrafts.set(selectedKeyProvider, currentTarget.value);
    else keyDrafts.delete(selectedKeyProvider);
    setSettingsFeedback('settingsHint', '');
    syncSettingsActions();
});
for (const [group, { hint }] of Object.entries(settingsGroups)) {
    document.getElementById(`settings-${group}`).addEventListener('change', () => {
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
    const wrapper = transcriptionModeSelect.closest('.model-select');
    if (wrapper) syncCustomSelect(wrapper);
    updateTranscriptionHint();
    syncSettingsActions();
}

restoreAnalysisPreference(lengthMode, REPORT_LENGTH_STORAGE_KEY);
lengthMode.addEventListener('change', () => localStorage.setItem(REPORT_LENGTH_STORAGE_KEY, lengthMode.value));
window.addEventListener('storage', event => {
    if (event.key === REPORT_LENGTH_STORAGE_KEY || event.key === null) {
        restoreAnalysisPreference(lengthMode, REPORT_LENGTH_STORAGE_KEY);
    }
    if (event.key === TRANSCRIPTION_MODE_STORAGE_KEY || event.key === null) syncTranscriptionPreference();
});

applyTheme(getPreferredTheme());
initSettingsWorkspace();
selectKeyProvider('openrouter');
syncTranscriptionPreference();
initModelSelects();
initCustomSelects();
const refreshReportTypeVisibility = initReportTypeVisibility(analysisType);
initReportTemplateEditor();
initGlossaryEditor();
void loadSettings();
void updateRecordingFolder();
