const API_BASE_URL = '';
const analysisType = document.getElementById('analysisType');
const lengthMode = document.getElementById('lengthMode');
const transcriptionModeSelect = document.getElementById('transcriptionMode');
const providerPicker = document.getElementById('keyProvider');

function updateTranscriptionHint() {
    const local = transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE;
    const tinyAsr = local && document.getElementById('localAsr').value === 'tinyasr';
    document.getElementById('localAsrField').hidden = !local;
    document.getElementById('localAsrHint').textContent = tinyAsr ? 'Русский, английский и украинский.' : 'Русский язык · около 245 МБ.';
    document.getElementById('tinyAsrLanguageField').hidden = !tinyAsr;
    document.getElementById('tinyAsrInstallField').hidden = !tinyAsr;
    document.getElementById('transcriptionAudioDestination').textContent = local
        ? 'Аудио остаётся на компьютере.'
        : 'Аудио отправляется в OpenRouter для расшифровки.';
    document.getElementById('connectOpenRouterForWhisper').hidden = !connectionSettings || connectionSettings.openrouter_configured;
}

const actions = [
    ['saveKeyBtn', () => void saveApiKey()],
    ['showKeyToggle', toggleKeyVisibility],
    ['providerAccountBtn', () => void openProviderPage(KEY_PROVIDERS[selectedKeyProvider].url)],
    ['disconnectProviderBtn', () => void saveApiKey(true)],
    ['connectOpenRouterForWhisper', () => {
        document.querySelector('[data-settings-panel="settings-connection"]').click();
        selectKeyProvider('openrouter');
        document.getElementById('returnToTranscription').hidden = false;
        revealSettingsTarget(document.getElementById('providerKeyInput'));
        document.getElementById('providerKeyInput').focus();
    }],
    ['returnToTranscription', () => {
        document.getElementById('returnToTranscription').hidden = true;
        document.querySelector('[data-settings-panel="settings-transcription"]').click();
    }],
    ['retrySettings', () => void loadSettings()],
    ['saveModelsBtn', () => void saveSettingGroup('models')],
    ['saveWhisperBtn', () => void saveSettingGroup('whisper')],
    ['saveCleanupBtn', () => void saveSettingGroup('cleanup')],
    ['saveTranscriptionBtn', () => void saveSettingGroup('transcription')],
    ['chooseRecordingFolder', () => void updateRecordingFolder('choose_recording_folder')],
    ['clearRecordingFolder', () => void updateRecordingFolder('clear_recording_folder')],
];
for (const [id, handler] of actions) {
    document.getElementById(id).addEventListener('click', handler);
}
document.getElementById('textProvider').addEventListener('change', event => {
    syncRouteDraft();
    if (Object.hasOwn(KEY_PROVIDERS, event.target.value)) selectKeyProvider(event.target.value);
    if (event.target.value === 'ollama') void checkOllama();
});
document.getElementById('modelRouteKeyBtn').addEventListener('click', () => {
    const provider = document.getElementById('textProvider').value;
    if (!Object.hasOwn(KEY_PROVIDERS,provider)) return;
    selectKeyProvider(provider);
    revealSettingsTarget(document.getElementById('providerKeyInput'));
    document.getElementById('providerKeyInput').focus();
});
 document.getElementById('modelAnalysis').addEventListener('change', event => {
    document.getElementById('reuseAnalysisModel').disabled = !event.target.value;
});
 document.getElementById('reuseAnalysisModel').addEventListener('click', () => {
    const selected = document.getElementById('modelAnalysis').value;
    if (!selected) return;
    const chat = document.getElementById('modelChat');
    chat.value = selected;
    syncCustomSelect(chat);
    chat.dispatchEvent(new Event('change', {bubbles:true}));
});
 document.getElementById('checkOllama').addEventListener('click', checkOllama);
document.getElementById('ollamaModel').addEventListener('change', event => {
    if (verifiedOllamaModels.has(event.target.value)) {
        setSettingsFeedback('ollamaStatus', 'Ollama доступна. Текст обрабатывается на этом компьютере.');
    }
});
document.getElementById('ollamaUrl').addEventListener('input', () => {
    resetOllama();
    syncSettingsActions();
});
document.getElementById('openrouterUpstream').addEventListener('input', syncSettingsActions);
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
        if (connectionSettings && !savingSettings) {
            setSettingsFeedback(hint, Object.keys(settingChanges(group)).length ? 'Есть несохранённые изменения.' : '');
        }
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

const refreshReportTypeVisibility = initReportTypeVisibility(analysisType);
initReportTemplateEditor();
void loadSettings();
void updateRecordingFolder();

// The model is downloaded only upon the user's request. The GPL CLI is separate.
const tinyAsrDownload = document.getElementById('tinyAsrDownload');
const tinyAsrStatus = document.getElementById('tinyAsrStatus');
const tinyAsrProgress = document.getElementById('tinyAsrProgress');
const tinyAsrHelper = document.getElementById('tinyAsrHelper');
let tinyAsrBusy = false;
function renderTinyAsr(status) {
    const busy = ['checking', 'downloading'].includes(status.state);
    tinyAsrDownload.disabled = busy || tinyAsrBusy;
    tinyAsrDownload.textContent = status.state === 'ready' ? 'Проверить TinyASR' : status.state === 'error' ? 'Повторить загрузку' : `Скачать TinyASR (≈ ${Math.ceil((status.total_install_bytes || 35337796) / 1048576)} МБ)`;
    tinyAsrProgress.hidden = status.state !== 'downloading';
    if (status.total_bytes > 0) tinyAsrProgress.value = Math.min(100, Math.floor(100 * status.downloaded_bytes / status.total_bytes));
    else tinyAsrProgress.removeAttribute('value');
    tinyAsrStatus.textContent = status.state === 'ready' ? 'TinyASR готов к работе'
        : status.state === 'checking' ? 'Проверяем файлы…'
        : status.state === 'downloading' ? (status.component === 'runtime' ? 'Скачиваем движок…' : 'Скачиваем модель…')
        : status.state === 'error' ? (status.message || 'Ошибка загрузки') : 'TinyASR не установлен';
    tinyAsrHelper.hidden = false;
    const manual = !status.helper_available && !status.runtime_download_available;
    document.getElementById('tinyAsrPath').textContent = manual ? `В сборке для разработки нужен отдельный CLI: ${status.model_directory || ''}` : '';
    const source = document.getElementById('tinyAsrSource');
    source.hidden = !status.source_url;
    source.dataset.url = status.source_url || '';
    if (manual) tinyAsrDownload.disabled = true;
}
async function tinyAsrSnapshot() {
    const response = await fetch('/api/transcription/tinyasr/status', {cache:'no-store', signal: AbortSignal.timeout(10000)});
    if (!response.ok) throw new Error('Нет связи с локальным сервисом');
    return await response.json();
}
async function refreshTinyAsr(download = false) {
    if (tinyAsrBusy) return;
    tinyAsrBusy = true;
    tinyAsrDownload.disabled = true;
    let status;
    try {
        if (download) {
            const response = await fetch('/api/transcription/tinyasr/prepare', {method:'POST', signal:AbortSignal.timeout(10000)});
            if (!response.ok) throw new Error('Не удалось начать загрузку');
        }
        const deadline = Date.now() + 15 * 60_000;
        do {
            status = await tinyAsrSnapshot();
            renderTinyAsr(status);
            if (!['checking','downloading'].includes(status.state)) break;
            await new Promise(resolve => setTimeout(resolve, 750));
        } while (Date.now() < deadline);
    } catch (error) {
        tinyAsrStatus.textContent = error.message || 'Не удалось получить статус TinyASR';
    } finally {
        tinyAsrBusy = false;
        tinyAsrDownload.disabled = !!status && (!status.helper_available && !status.runtime_download_available || ['checking','downloading'].includes(status.state));
    }
}
tinyAsrDownload.addEventListener('click', () => void refreshTinyAsr(true));
document.getElementById('tinyAsrSource').addEventListener('click', event => void openProviderPage(event.currentTarget.dataset.url).catch(() => {tinyAsrStatus.textContent = 'Не удалось открыть исходный код';}));
document.getElementById('tinyAsrModelLicense').addEventListener('click', () => void openProviderPage('https://huggingface.co/TelegramMessenger/TinyASR').catch(() => {tinyAsrStatus.textContent = 'Не удалось открыть лицензию модели';}));
void refreshTinyAsr();
