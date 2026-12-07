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
    const autoPaste = document.getElementById('nativeAutoPaste');
    const setAutoPasteChecked = initSettingsSwitch(autoPaste);
    const apply = document.getElementById('nativeShortcutSave');
    const shortcutField = { input: shortcut, get: 'get_dictation_shortcut', set: 'set_dictation_shortcut', param: 'shortcut', value: () => normalizeShortcut(shortcut.value) };
    const fields = [
        shortcutField,
        { input: autoPaste, get: 'get_auto_paste', set: 'set_auto_paste', param: 'enabled', value: () => autoPaste.checked },
    ];
    const invoke = window.__openSpeekInvoke;
    const status = 'nativeShortcutStatus';
    let saving = false;

    shortcut.addEventListener('focus', () => shortcut.select());
    shortcut.addEventListener('keydown', event => {
        if (event.isComposing || event.repeat) return;
        if (event.key === 'Escape') {
            event.preventDefault();
            shortcut.value = shortcutField.saved;
            shortcut.select();
            updateFeedback();
            return;
        }
        if (event.key === 'Tab' && !event.metaKey && !event.ctrlKey && !event.altKey) return;
        if (event.shiftKey && !event.metaKey && !event.ctrlKey && !event.altKey && event.key.length === 1) return;
        if ((event.metaKey || event.ctrlKey) && !event.altKey && /^Key[ACVXYZ]$/.test(event.code)) return;
        const value = shortcutFromKeyEvent(event);
        if (!value) return;
        event.preventDefault();
        event.stopPropagation();
        shortcut.value = value;
        shortcut.select();
        updateFeedback();
    });

    function sync() {
        const dirty = fields.some(field => field.saved !== undefined && field.saved !== field.value());
        const invalid = shortcutField.saved !== undefined && shortcutField.saved !== shortcutField.value()
            && !shortcutField.value().includes('+');
        apply.disabled = saving || invalid || !dirty;
        setSettingsDirty('capture', dirty);
        return { dirty, invalid };
    }

    function updateFeedback() {
        const { dirty, invalid } = sync();
        setSettingsFeedback(status, invalid ? 'Добавьте Ctrl, Alt, Shift или ⌘.' : dirty ? 'Есть несохранённые изменения.' : '', invalid);
    }

    for (const { input } of fields) {
        input.addEventListener('input', updateFeedback);
    }
    apply.addEventListener('click', async () => {
        saving = true;
        for (const field of fields) field.input.disabled = true;
        sync();
        setSettingsFeedback(status, 'Применяем настройки…');
        const errors = [];
        for (const field of fields) {
            if (field.saved === undefined || field.saved === field.value()) continue;
            try {
                field.saved = await invoke(field.set, { [field.param]: field.value() });
                if (field.input === autoPaste) setAutoPasteChecked(field.saved);
                else shortcut.value = field.saved;
            } catch (error) {
                const label = field.input === autoPaste ? 'Автовставка' : 'Сочетание клавиш';
                errors.push(`${label} — ${error.message || error}`);
            }
        }
        saving = false;
        for (const field of fields) field.input.disabled = field.saved === undefined;
        setSettingsFeedback(status, errors.join('. ') || 'Настройки применены.', errors.length > 0);
        sync();
    });

    const results = await Promise.allSettled(fields.map(field => invoke(field.get)));
    for (const [index, result] of results.entries()) {
        if (result.status !== 'fulfilled') continue;
        const field = fields[index];
        field.saved = result.value;
        if (field.input === autoPaste) setAutoPasteChecked(result.value, false);
        else shortcut.value = result.value;
        field.input.disabled = false;
    }
    const failed = results.some(result => result.status === 'rejected');
    setSettingsFeedback(status, failed ? 'Не удалось полностью загрузить настройки диктовки.' : '', failed);
    sync();
})();
