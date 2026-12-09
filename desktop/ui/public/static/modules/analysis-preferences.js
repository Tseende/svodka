const LOCAL_TRANSCRIPTION_MODE = 'local';
const CLOUD_TRANSCRIPTION_MODE = 'cloud';
const TRANSCRIPTION_MODE_STORAGE_KEY = 'openspeek.transcriptionMode';
const CALL_CLEANUP_STORAGE_KEY = 'openspeek.callTranscriptCleanup';
const REPORT_LENGTH_STORAGE_KEY = 'openspeek.reportLength';
const REPORT_TYPES_STORAGE_KEY = 'openspeek.hiddenReportTypes';

function restoreAnalysisPreference(select, key) {
    const saved = localStorage.getItem(key);
    if (Array.from(select.options).some(option => option.value === saved && !option.disabled)) {
        select.value = saved;
    } else {
        const defaultOption = Array.from(select.options).find(option => option.defaultSelected);
        if (defaultOption) select.value = defaultOption.value;
    }
}

function bindAnalysisPreferences(length, transcription, onModeChange) {
    const fields = [
        [length, REPORT_LENGTH_STORAGE_KEY, () => {}],
        [transcription, TRANSCRIPTION_MODE_STORAGE_KEY, onModeChange],
    ];
    for (const [select, key, onChange] of fields) {
        restoreAnalysisPreference(select, key);
        select.addEventListener('change', () => {
            localStorage.setItem(key, select.value);
            onChange();
        });
        window.addEventListener('storage', event => {
            if (event.key === key || event.key === null) {
                restoreAnalysisPreference(select, key);
                onChange();
            }
        });
    }
}

const PROCESSING_BACKEND_LABELS = Object.freeze({ cpu: 'ЦП', coreml: 'Core ML', directml: 'DirectML', metal: 'Metal', vulkan: 'Vulkan' });
