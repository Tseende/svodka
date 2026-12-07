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

(async () => {
    const shortcut = document.getElementById('nativeShortcut');
    const autoPaste = document.getElementById('nativeAutoPaste');
    const setAutoPasteChecked = initSettingsSwitch(autoPaste);
    const apply = document.getElementById('nativeShortcutSave');
    const fields = [
        { input: shortcut, get: 'get_dictation_shortcut', set: 'set_dictation_shortcut', param: 'shortcut', value: () => shortcutValue },
        { input: autoPaste, get: 'get_auto_paste', set: 'set_auto_paste', param: 'enabled', value: () => autoPaste.checked },
    ];
    const invoke = window.__openSpeekInvoke;
    const status = 'nativeShortcutStatus';
    let saving = false;
    let capturing = false;
    let shortcutValue = '';

    function showShortcut(value = shortcutValue) {
        shortcutValue = value;
        shortcut.textContent = value;
    }

    function endCapture() {
        if (!capturing) return;
        capturing = false;
        showShortcut();
        setSettingsFeedback(status, '');
        sync();
    }

    shortcut.addEventListener('click', () => {
        if (capturing) return endCapture();
        capturing = true;
        shortcut.textContent = 'Нажмите сочетание…';
        setSettingsFeedback(status, 'Нажмите клавиши одновременно. Esc — отмена.');
        sync();
    });
    shortcut.addEventListener('blur', endCapture);
    shortcut.addEventListener('keydown', event => {
        if (!capturing) return;
        const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
        if (event.key === 'Tab' && !event.metaKey && !event.ctrlKey && !event.altKey) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat || ['Meta', 'Control', 'Alt', 'Shift'].includes(event.key)) return;
        if (event.key === 'Escape') return endCapture();

        const value = shortcutFromKeyEvent(event);
        if (!value) {
            setSettingsFeedback(status, modified
                ? 'Эта клавиша не поддерживается. Попробуйте другое сочетание.'
                : 'Добавьте Ctrl, Alt, Shift или ⌘.', true);
            return;
        }
        shortcutValue = value;
        endCapture();
        if (!apply.disabled) setSettingsFeedback(status, 'Есть несохранённые изменения.');
    });

    function sync() {
        const dirty = fields.some(field => field.saved !== undefined && field.saved !== field.value());
        apply.disabled = saving || capturing || !dirty;
        setSettingsDirty('capture', dirty);
    }

    for (const { input } of fields) {
        input.addEventListener('input', () => {
            setSettingsFeedback(status, '');
            sync();
        });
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
                else showShortcut(field.saved);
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
        else showShortcut(result.value);
        field.input.disabled = false;
    }
    const failed = results.some(result => result.status === 'rejected');
    setSettingsFeedback(status, failed ? 'Не удалось полностью загрузить настройки диктовки.' : '', failed);
})();
