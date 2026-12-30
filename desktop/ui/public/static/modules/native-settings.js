function shortcutFromKeyEvent(event) {
    const modifiers = [
        event.metaKey && 'Cmd',
        event.ctrlKey && 'Ctrl',
        event.altKey && 'Alt',
        event.shiftKey && 'Shift',
    ].filter(Boolean);
    const key = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(event.code);
    const supportedCode = /^(?:F(?:[1-9]|1[0-9]|2[0-4])|Space|Enter|Tab|Backspace|Delete|Insert|Home|End|PageUp|PageDown|Arrow(?:Up|Down|Left|Right)|Backquote|Backslash|BracketLeft|BracketRight|Comma|Equal|Minus|Period|Quote|Semicolon|Slash)$/.test(event.code);
    if (!modifiers.length || (!key && !supportedCode)) return null;
    return [...modifiers, key ? key[1] || key[2] : event.code].join('+');
}

function normalizeShortcut(value) {
    const modifiers = { '⌘': 'Cmd', '⌃': 'Ctrl', '⌥': 'Alt', '⇧': 'Shift' };
    return value.replace(/([⌘⌃⌥⇧])\s*\+?/g, (_, symbol) => modifiers[symbol] + '+')
        .split('+').map(part => part.trim()).join('+');
}

(async () => {
    const shortcut = document.getElementById('nativeShortcut');
    const enabled = document.getElementById('nativeDictationEnabled');
    const autoPaste = document.getElementById('nativeAutoPaste');
    const setEnabledChecked = initSettingsSwitch(enabled);
    const setAutoPasteChecked = initSettingsSwitch(autoPaste);
    const apply = document.getElementById('nativeShortcutSave');
    const invoke = window.__openSpeekInvoke;
    const status = 'nativeShortcutStatus';
    let saving = false;
    let savedPreferences;
    let savedAutoPaste;

    function showPreferences(preferences, animate = true) {
        savedPreferences = preferences;
        shortcut.value = preferences.shortcut;
        setEnabledChecked(preferences.enabled, animate);
    }

    function showAutoPaste(value, animate = true) {
        savedAutoPaste = value;
        setAutoPasteChecked(value, animate);
    }

    function editShortcut(value) {
        shortcut.value = value;
        shortcut.select();
        updateFeedback();
    }

    shortcut.addEventListener('focus', () => shortcut.select());
    shortcut.addEventListener('paste', event => {
        const text = event.clipboardData?.getData('text/plain');
        if (!text) return;
        event.preventDefault();
        editShortcut(normalizeShortcut(text));
    });
    shortcut.addEventListener('keydown', event => {
        if (event.isComposing || event.repeat) return;
        if (event.key === 'Escape') {
            event.preventDefault();
            editShortcut(savedPreferences.shortcut);
            return;
        }
        if (event.key === 'Tab' && !event.metaKey && !event.ctrlKey && !event.altKey) return;
        const primaryModifier = event.metaKey || event.ctrlKey;
        const editKey = /^Key[ACVXYZ]$/.test(event.code) || /^[acvxyz]$/i.test(event.key);
        if (primaryModifier && !event.altKey && editKey) return;
        if (event.shiftKey && !primaryModifier && !event.altKey && (event.key.length === 1 || event.key === 'Insert')) return;
        const value = shortcutFromKeyEvent(event);
        if (!value) return;
        event.preventDefault();
        event.stopPropagation();
        editShortcut(value);
    });

    function sync() {
        const current = { shortcut: normalizeShortcut(shortcut.value), enabled: enabled.checked };
        const shortcutChanged = savedPreferences !== undefined && savedPreferences.shortcut !== current.shortcut;
        const preferencesChanged = Boolean(savedPreferences && (shortcutChanged || savedPreferences.enabled !== current.enabled));
        const autoPasteChanged = savedAutoPaste !== undefined && savedAutoPaste !== autoPaste.checked;
        const dirty = preferencesChanged || autoPasteChanged;
        const invalid = shortcutChanged && !current.shortcut.includes('+');
        apply.disabled = saving || invalid || !dirty;
        setSettingsDirty('dictation', dirty);
        return { current, preferencesChanged, autoPasteChanged, dirty, invalid };
    }

    function updateFeedback() {
        const { dirty, invalid } = sync();
        setSettingsFeedback(status, invalid ? 'Добавьте Ctrl, Alt, Shift или ⌘.' : dirty ? 'Есть несохранённые изменения.' : '', invalid);
    }

    for (const input of [shortcut, enabled, autoPaste]) {
        input.addEventListener('input', updateFeedback);
    }
    apply.addEventListener('click', async () => {
        if (apply.disabled) return;
        saving = true;
        shortcut.disabled = enabled.disabled = autoPaste.disabled = true;
        const { current, preferencesChanged, autoPasteChanged } = sync();
        setSettingsFeedback(status, 'Применяем настройки…');
        const errors = [];
        if (preferencesChanged) {
            try {
                showPreferences(await invoke('set_dictation_preferences', { preferences: current }));
            } catch (error) {
                errors.push(`Диктовка — ${error.message || error}`);
            }
        }
        if (autoPasteChanged) {
            try {
                showAutoPaste(await invoke('set_auto_paste', { enabled: autoPaste.checked }));
            } catch (error) {
                errors.push(`Автовставка — ${error.message || error}`);
            }
        }
        saving = false;
        enableLoadedControls();
        setSettingsFeedback(status, errors.join('. ') || 'Настройки применены.', errors.length > 0);
        sync();
    });

    function enableLoadedControls() {
        shortcut.disabled = enabled.disabled = savedPreferences === undefined;
        autoPaste.disabled = savedAutoPaste === undefined;
    }

    const [preferences, paste] = await Promise.allSettled([
        invoke('get_dictation_preferences'),
        invoke('get_auto_paste'),
    ]);
    if (preferences.status === 'fulfilled') showPreferences(preferences.value, false);
    if (paste.status === 'fulfilled') showAutoPaste(paste.value, false);
    enableLoadedControls();
    const failed = savedPreferences === undefined || savedAutoPaste === undefined;
    setSettingsFeedback(status, failed ? 'Не удалось полностью загрузить настройки диктовки.' : '', failed);
    sync();
})();
