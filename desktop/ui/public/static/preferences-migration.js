// Copy legacy settings once, preserving any values already saved by OpenSpeek.
(function migratePreferences(root) {
    const keys = [
        'audioPreferences', 'cloudTranscriptionConsent', 'transcriptionMode',
        'reportLength', 'theme', 'view', 'navCollapsed',
        'hiddenReportTypes',
    ];
    function migrate(storage) {
        for (const key of keys) {
            const oldValue = storage.getItem(`rmbot.${key}`);
            if (oldValue !== null && storage.getItem(`openspeek.${key}`) === null) {
                storage.setItem(`openspeek.${key}`, oldValue);
            }
        }
    }
    if (typeof module === 'object' && module.exports) module.exports = migrate;
    try { if (root.localStorage) migrate(root.localStorage); } catch (_) { /* Storage may be unavailable. */ }
}(typeof globalThis !== 'undefined' ? globalThis : this));
