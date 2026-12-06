(async () => {
    const shortcut = document.getElementById('nativeShortcut');
    const autoPaste = document.getElementById('nativeAutoPaste');
    const setAutoPasteChecked = initSettingsSwitch(autoPaste);
    const apply = document.getElementById('nativeShortcutSave');
    const fields = [
        { input: shortcut, get: 'get_dictation_shortcut', set: 'set_dictation_shortcut', param: 'shortcut', value: () => shortcut.value.trim() },
        { input: autoPaste, get: 'get_auto_paste', set: 'set_auto_paste', param: 'enabled', value: () => autoPaste.checked },
    ];
    const invoke = window.__openSpeekInvoke;
    const status = 'nativeShortcutStatus';
    let saving = false;

    function sync() {
        const dirty = fields.some(field => field.saved !== undefined && field.saved !== field.value());
        apply.disabled = saving || !dirty;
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
})();
