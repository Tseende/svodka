// ===== settings — API key, models (page «Настройки») =====

const MODEL_LABELS = {
    'deepseek/deepseek-v4.1-flash-1017': 'DeepSeek V4.1 Flash 1017',
    'google/gemini-3.8-flash': 'Gemini 3.8 Flash',
    'qwen/qwen3.8-flash': 'Qwen 3.8 Flash',
    'xiaomi/mimo-v2.6-pro-ultraspeed': 'Xiaomi MiMo V2.6 Pro UltraSpeed',
    'xiaomi/mimo-v2.6-pro': 'Xiaomi MiMo V2.6 Pro — сильная, вдвое дешевле DeepSeek Pro',
    'deepseek/deepseek-v4.1-flash': 'DeepSeek V4.1 Flash — быстрая, свежая версия Flash',
    'z-ai/glm-5.3-flash': 'GLM 5.3 Flash — дешёвая и быстрая, для чата',
    'deepseek/deepseek-v4-pro': 'DeepSeek V4 Pro',
    'deepseek/deepseek-v4-flash': 'DeepSeek V4 Flash — самая дешёвая из DeepSeek',
    'qwen/qwen3.7-plus': 'Qwen3.7 Plus — средняя по цене',
    'google/gemini-2.5-flash': 'Gemini 2.5 Flash — очень дешёвая, хорошая базовая',
    'openai/gpt-4o-mini': 'GPT-4o mini — дешёвая, базовая',
    'openai/whisper-large-v3-turbo': 'Whisper V3 Turbo — быстрая транскрибация',
    'openai/whisper-large-v3': 'Whisper V3 — точнее, но медленнее',
};

const MODEL_BRANDS = new Map([
    ['xiaomi', 'xiaomi'],
    ['deepseek', 'deepseek'],
    ['qwen', 'qwen'],
    ['z-ai', 'zhipu'],
    ['google', 'gemini'],
    ['openai', 'openai'],
    ['cloud', 'openai'],
]);

const REASONING_LABELS = {
    auto: 'Авто — как решит сама модель',
    off: 'Выкл — быстро, отчёт скупее',
    low: 'Низкий — хороший баланс скорости и деталей',
    high: 'Высокий — максимум внимания к деталям, дольше',
};

function shortModelName(model) {
    return (MODEL_LABELS[model] || model || '').split(' — ')[0];
}

function modelIcon(model) {
    const brand = MODEL_BRANDS.get(model.split('/')[0]);
    if (brand) {
        const icon = document.createElement('img');
        icon.className = 'model-icon';
        icon.classList.toggle('is-monochrome', brand === 'openai' || brand === 'qwen');
        icon.src = `/static/vendor/thesvg/${brand}.svg`;
        icon.alt = '';
        return icon;
    }
    return appIcon(model === 'local' ? 'i-microphone' : 'i-sparkles');
}

function renderModelOptions(select) {
    const wrapper = select.closest('.model-select');
    if (!wrapper) return;
    const menu = wrapper.querySelector('.custom-select-menu');
    menu.replaceChildren(...Array.from(select.options, option => {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'custom-select-option';
        button.dataset.value = option.value;
        button.append(modelIcon(option.value), document.createTextNode(option.text));
        return button;
    }));
    syncCustomSelect(wrapper);
}

function initModelSelects() {
    document.querySelectorAll('[data-model-select]').forEach(select => {
        const wrapper = document.createElement('div');
        wrapper.className = 'custom-select model-select';
        wrapper.dataset.customSelect = '';
        wrapper.dataset.selectTarget = select.id;
        wrapper.innerHTML = `
            <button type="button" class="custom-select-trigger" aria-haspopup="listbox" aria-expanded="false">
                <span class="model-select-icon" aria-hidden="true"></span>
                <span class="custom-select-label"></span>
            </button>
            <div class="custom-select-menu" role="listbox"></div>
        `;
        select.before(wrapper);
        wrapper.appendChild(select);
        select.hidden = true;

        const trigger = wrapper.querySelector('.custom-select-trigger');
        const triggerLabel = trigger.querySelector('.custom-select-label');
        const menu = wrapper.querySelector('.custom-select-menu');
        const title = document.getElementById(`${select.id}Title`);
        trigger.id = `${select.id}Button`;
        triggerLabel.id = `${select.id}Value`;
        menu.id = `${select.id}Options`;
        title.htmlFor = trigger.id;
        trigger.setAttribute('aria-labelledby', `${title.id} ${triggerLabel.id}`);
        const description = select.getAttribute('aria-describedby');
        if (description) trigger.setAttribute('aria-describedby', description);
        trigger.setAttribute('aria-controls', menu.id);
        menu.setAttribute('aria-labelledby', title.id);
        renderModelOptions(select);
    });
}

function fillModelSelect(el, models, selected) {
    if (!el) return;
    el.innerHTML = '';
    for (const m of models || []) {
        const opt = document.createElement('option');
        opt.value = m;
        opt.textContent = MODEL_LABELS[m] || m;
        if (m === selected) opt.selected = true;
        el.appendChild(opt);
    }
    if (selected && !(models || []).includes(selected)) {
        const opt = document.createElement('option');
        opt.value = selected;
        opt.textContent = selected;
        opt.selected = true;
        el.appendChild(opt);
    }
    renderModelOptions(el);
}

function fillReasoningSelect(el, levels, selected) {
    if (!el) return;
    el.innerHTML = '';
    for (const level of levels || []) {
        const opt = document.createElement('option');
        opt.value = level;
        opt.textContent = REASONING_LABELS[level] || level;
        opt.selected = level === selected;
        el.appendChild(opt);
    }
}

const KEY_PROVIDERS = {
    openrouter: { name: 'OpenRouter', placeholder: 'sk-or-v1-…', url: 'https://openrouter.ai/keys',
        description: 'Модели для отчётов и чата, облачная расшифровка Whisper.' },
    deepseek: { name: 'DeepSeek', placeholder: 'sk-…', url: 'https://platform.deepseek.com/usage',
        description: 'С этим ключом для отчётов и чата доступны только DeepSeek Flash и Pro. ' },
};
const settingsGroups = {
    models: {
        fields: { analysis_model: 'modelAnalysis', chat_model: 'modelChat', analysis_reasoning: 'modelReasoning' },
        button: 'saveModelsBtn',
        hint: 'modelsHint',
    },
    transcription: {
        fields: { transcription_model: 'modelTranscription', gigaam_device: 'gigaamDevice', diarization_device: 'diarizationDevice' },
        button: 'saveTranscriptionBtn',
        hint: 'transcriptionSettingsHint',
    },
};
const savedValues = new Map();
const keyDrafts = new Map();
let selectedKeyProvider = '';
let connectionSettings = null;
let savingSettings = false;

function setSettingsDirty(section, dirty) {
    const marker = document.querySelector(`[data-settings-panel="settings-${section}"] .settings-dirty`);
    marker.hidden = !dirty;
}

function setSettingsFeedback(id, message, error = false) {
    const element = document.getElementById(id);
    element.textContent = message;
    element.classList.toggle('is-error', error);
}

function settingChanges(group) {
    const entries = Object.entries(settingsGroups[group].fields);
    if (group === 'transcription') entries.push(['transcription_mode', 'transcriptionMode']);
    return Object.fromEntries(entries.flatMap(([key, id]) => {
        const value = document.getElementById(id).value;
        return savedValues.has(id) && savedValues.get(id) !== value ? [[key, value]] : [];
    }));
}

function syncSettingsActions() {
    const key = document.getElementById('providerKeyInput').value.trim();
    document.getElementById('saveKeyBtn').disabled = savingSettings || !key;
    document.getElementById('removeDeepseekBtn').disabled = savingSettings;
    setSettingsDirty('connection', keyDrafts.size > 0);
    for (const [group, { button }] of Object.entries(settingsGroups)) {
        const dirty = Object.keys(settingChanges(group)).length > 0;
        document.getElementById(button).disabled = savingSettings || !connectionSettings || !dirty;
        setSettingsDirty(group, dirty);
    }
}

function renderProviderStatus() {
    const saved = connectionSettings?.[selectedKeyProvider + '_configured'];
    const status = document.getElementById('settingsStatus');
    status.textContent = !connectionSettings ? 'Проверяем подключение…' : saved
        ? 'Ключ сохранён · ' + connectionSettings[selectedKeyProvider + '_key_masked'] : 'Ключ ещё не добавлен';
    status.classList.toggle('is-ok', Boolean(saved));
    status.classList.toggle('is-warn', saved === false);
    document.getElementById('removeDeepseekBtn').hidden = !(selectedKeyProvider === 'deepseek' && saved);
}

function selectKeyProvider(provider) {
    selectedKeyProvider = provider;
    const config = KEY_PROVIDERS[provider];
    document.querySelector(`input[name="keyProvider"][value="${provider}"]`).checked = true;
    const input = document.getElementById('providerKeyInput');
    input.type = 'password';
    input.value = keyDrafts.get(provider) || '';
    input.placeholder = config.placeholder;
    document.getElementById('providerKeyLabel').textContent = 'API-ключ ' + config.name;
    document.getElementById('providerDescription').textContent = config.description;
    document.getElementById('providerAccountBtn').textContent = 'Кабинет ' + config.name;
    document.getElementById('showKeyToggle').textContent = 'Показать';
    setSettingsFeedback('settingsHint', '');
    renderProviderStatus();
    syncSettingsActions();
}

async function updateRecordingFolder(command = 'recording_folder') {
    const status = document.getElementById('recordingFolder');
    const choose = document.getElementById('chooseRecordingFolder');
    const clear = document.getElementById('clearRecordingFolder');
    choose.disabled = clear.disabled = true;
    try {
        const folder = await window.__openSpeekInvoke(command);
        status.textContent = folder || 'Автосохранение выключено';
        choose.textContent = folder ? 'Изменить папку' : 'Выбрать папку';
        clear.hidden = !folder;
        status.classList.remove('is-error');
    } catch (error) {
        status.textContent = 'Не удалось получить или изменить папку. ' + (error.message || error);
        status.classList.add('is-error');
    } finally {
        choose.disabled = clear.disabled = false;
    }
}

function renderSettings(s, applied = {}) {
    connectionSettings = s;
    renderProviderStatus();
    document.getElementById('settingsFilePath').textContent = s.settings_file || '';

    const fields = [
        ['analysis_model', 'modelAnalysis', el => fillModelSelect(el, s.analysis_models, s.analysis_model)],
        ['chat_model', 'modelChat', el => fillModelSelect(el, s.analysis_models, s.chat_model)],
        ['analysis_reasoning', 'modelReasoning', el => fillReasoningSelect(el, s.reasoning_levels, s.analysis_reasoning)],
        ['transcription_model', 'modelTranscription', el => fillModelSelect(el, s.transcription_models, s.transcription_model)],
        ['gigaam_device', 'gigaamDevice', el => fillDeviceSelect(el, s.gigaam_device, s.gigaam_gpu_backend)],
        ['diarization_device', 'diarizationDevice', el => fillDeviceSelect(el, s.diarization_device, s.diarization_gpu_backend)],
    ];
    for (const [key, id, fill] of fields) {
        const select = document.getElementById(id);
        const draft = select.value;
        const changed = savedValues.has(id) && draft !== savedValues.get(id) && draft !== applied[key];
        fill(select);
        savedValues.set(id, select.value);
        if (!changed) continue;
        if (Array.from(select.options).some(option => option.value === draft)) {
            select.value = draft;
            const wrapper = select.closest('.model-select');
            if (wrapper) syncCustomSelect(wrapper);
        } else {
            const group = Object.values(settingsGroups).find(({ fields }) => fields[key]);
            setSettingsFeedback(group.hint, 'После смены провайдера выбранная модель недоступна. Выберите другую.', true);
        }
    }
    syncSettingsActions();
}

function fillDeviceSelect(select, selected, gpuBackend) {
    const gpu = PROCESSING_BACKEND_LABELS[gpuBackend];
    select.replaceChildren(new Option('ЦП', 'cpu'));
    if (gpu) select.add(new Option(`Графика · ${gpu}`, 'gpu'));
    select.value = gpu && selected === 'gpu' ? 'gpu' : 'cpu';
}

async function requestSettings(body) {
    const init = body ? {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
    } : { cache: 'no-store' };
    const response = await fetch(`${API_BASE_URL}/api/settings`, init);
    const data = await response.json().catch(() => ({}));
    if (!response.ok || !data.settings) throw new Error(data.detail || `HTTP ${response.status}`);
    return data.settings;
}

async function loadSettings() {
    const retry = document.getElementById('retrySettings');
    const loadError = document.getElementById('connectionLoadError');
    retry.hidden = loadError.hidden = true;
    const previousSettings = connectionSettings;
    try {
        const settings = await requestSettings();
        if (connectionSettings !== previousSettings) return;
        renderSettings(settings);
        for (const { hint } of Object.values(settingsGroups)) setSettingsFeedback(hint, '');
    } catch (_) {
        if (connectionSettings !== previousSettings) return;
        retry.hidden = loadError.hidden = false;
        setSettingsFeedback('connectionLoadError', 'Нет связи с локальным сервисом.', true);
        document.getElementById('settingsStatus').textContent = 'Не удалось проверить ключ.';
        for (const { hint } of Object.values(settingsGroups)) {
            setSettingsFeedback(hint, 'Не удалось загрузить настройки. Повторите загрузку в разделе «Подключение».', true);
        }
    }
}

function toggleKeyVisibility() {
    const input = document.getElementById('providerKeyInput');
    const btn = document.getElementById('showKeyToggle');
    if (!input || !btn) return;
    const shown = input.type === 'text';
    input.type = shown ? 'password' : 'text';
    btn.textContent = shown ? 'Показать' : 'Скрыть';
}

async function saveApiKey(remove = false) {
    const provider = selectedKeyProvider;
    if (savingSettings || (remove && provider !== 'deepseek')) return;
    const input = document.getElementById('providerKeyInput');
    const key = remove ? '' : input.value.trim();
    if (!key && !remove) return;

    const picker = document.querySelector('.provider-picker');
    savingSettings = picker.disabled = input.disabled = true;
    syncSettingsActions();
    setSettingsFeedback('settingsHint', remove ? 'Отключаем DeepSeek…' : 'Сохраняем ключ…');
    try {
        const settings = await requestSettings({ [provider + '_api_key']: key });
        if (!remove) {
            keyDrafts.delete(provider);
            input.value = '';
        }
        renderSettings(settings);
        document.getElementById('connectionLoadError').hidden = true;
        document.getElementById('retrySettings').hidden = true;
        for (const { hint } of Object.values(settingsGroups)) {
            const status = document.getElementById(hint);
            if (status.textContent.startsWith('Не удалось загрузить настройки')) setSettingsFeedback(hint, '');
        }
        setSettingsFeedback('settingsHint', remove ? 'DeepSeek отключён.' : 'Ключ сохранён.');
    } catch (error) {
        setSettingsFeedback('settingsHint', 'Не удалось сохранить ключ. ' + error.message, true);
    } finally {
        savingSettings = picker.disabled = input.disabled = false;
        syncSettingsActions();
    }
}

async function saveSettingGroup(group) {
    const changes = settingChanges(group);
    if (savingSettings || !connectionSettings || !Object.keys(changes).length) return;
    const { hint } = settingsGroups[group];
    const { transcription_mode: mode, ...settings } = changes;
    savingSettings = true;
    syncSettingsActions();
    setSettingsFeedback(hint, 'Применяем настройки…');
    try {
        if (Object.keys(settings).length) renderSettings(await requestSettings(settings), settings);
        if (mode) {
            localStorage.setItem(TRANSCRIPTION_MODE_STORAGE_KEY, mode);
            savedValues.set('transcriptionMode', mode);
        }
        setSettingsFeedback(hint, 'Настройки применены.');
    } catch (error) {
        setSettingsFeedback(hint, 'Не удалось применить настройки. ' + error.message, true);
    } finally {
        savingSettings = false;
        syncSettingsActions();
    }
}

async function openProviderPage(url) {
    if (!url) return;
    await window.__openSpeekInvoke('open_external', { url });
}

function initSettingsWorkspace() {
    const view = document.querySelector('.settings-view');
    const categories = [...view.querySelectorAll('[data-settings-panel]')];
    const panels = [...view.querySelectorAll('.settings-panel')];

    for (const category of categories) {
        category.addEventListener('click', () => {
            const id = category.dataset.settingsPanel;
            for (const panel of panels) panel.hidden = panel.id !== id;
            for (const item of categories) {
                if (item === category) item.setAttribute('aria-current', 'true');
                else item.removeAttribute('aria-current');
            }
            const heading = document.getElementById(id).querySelector('h2');
            view.querySelector('.settings-content').scrollTop = 0;
            view.scrollTop = 0;
            heading.focus({ preventScroll: true });
        });
    }

    document.getElementById('settingsTheme').addEventListener('change', event => {
        setThemePreference(event.currentTarget.value);
    });
}
