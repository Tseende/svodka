// ===== settings — API key, models (page «Настройки») =====

const MODEL_LABELS = {
    'deepseek-flash': 'DeepSeek Flash (прямой API)',
    'deepseek-v4-pro': 'DeepSeek V4 Pro (прямой API)',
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
    ['openrouter', 'openrouter'],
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

// Keep routing mode, exact model family, and MCP clients distinct. Do not infer
// a brand from arbitrary Ollama names or unknown model IDs.
function modelIconIdentity(model, controlId = '') {
    if (controlId === 'textProvider' && !model) return { symbol: 'settings-icon-ban' };
    if (controlId === 'transcriptionMode') {
        return { symbol: model === 'cloud' ? 'settings-icon-cloud' : 'settings-icon-device-desktop' };
    }
    if (controlId === 'localAsr') {
        return model === 'tinyasr' ? { brand: 'telegram' } : { symbol: 'settings-icon-waveform' };
    }
    if (controlId === 'mcpClient') {
        const brand = new Map([['codex', 'codex-openai'], ['claude', 'claude-code'], ['hermes', 'nousresearch-hermes']]).get(model);
        return brand ? { brand } : { symbol: 'settings-icon-robot' };
    }
    if (controlId === 'ollamaModel') return { symbol: 'settings-icon-brain' };
    const brand = model === 'ollama' ? 'ollama'
        : /^deepseek-(?:flash|v4-pro)$/.test(model) ? 'deepseek'
        : MODEL_BRANDS.get(model.split('/')[0]);
    return brand ? { brand } : { symbol: model === 'local' ? 'i-microphone' : 'i-sparkles' };
}

function modelIcon(model, controlId = '') {
    const { brand, symbol } = modelIconIdentity(model, controlId);
    if (brand) {
        const icon = document.createElement('img');
        icon.className = 'model-icon';
        icon.classList.toggle('is-monochrome', ['openai', 'openrouter', 'qwen', 'ollama', 'codex-openai', 'nousresearch-hermes'].includes(brand));
        icon.src = `/static/vendor/thesvg/${brand}.svg`;
        icon.alt = '';
        icon.setAttribute('aria-hidden', 'true');
        return icon;
    }
    return appIcon(symbol);
}

function fillModelSelect(el, models, selected) {
    if (!el) return;
    el.innerHTML = '';
    if (!selected) {
        const placeholder = document.createElement('option');
        placeholder.value = '';
        placeholder.textContent = 'Выберите модель';
        el.appendChild(placeholder);
    }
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
        description: 'Ключ для OpenRouter. Используйте его для отчётов или облачной расшифровки. Каждый режим включается отдельно.' },
    deepseek: { name: 'DeepSeek', placeholder: 'sk-…', url: 'https://platform.deepseek.com/api_keys',
        description: 'Сохранение ключа само по себе не переключает провайдера текста.' },
};
const settingsGroups = {
    models: {
        fields: { text_provider: 'textProvider', ollama_url: 'ollamaUrl', ollama_model: 'ollamaModel', openrouter_upstream: 'openrouterUpstream', analysis_model: 'modelAnalysis', chat_model: 'modelChat', analysis_reasoning: 'modelReasoning' },
        button: 'saveModelsBtn',
        hint: 'modelsHint',
        section: 'providerModels',
    },
    whisper: {
        fields: { transcription_model: 'modelTranscription' },
        button: 'saveWhisperBtn',
        hint: 'whisperHint',
        section: 'providerWhisper',
    },
    cleanup: {
        fields: { cleanup_transcript: 'callTranscriptCleanup' },
        button: 'saveCleanupBtn',
        hint: 'cleanupSettingsHint',
        section: 'providerCleanup',
    },
    transcription: {
        fields: { transcription_mode: 'transcriptionMode', local_asr: 'localAsr', tinyasr_language: 'tinyAsrLanguage' },
        button: 'saveTranscriptionBtn',
        hint: 'transcriptionSettingsHint',
        section: 'settings-transcription',
    },
};
const savedValues = new Map();
const keyDrafts = new Map();
let selectedKeyProvider = '';
let connectionSettings = null;
let savingSettings = false;
let settingsDirtyReported = false;

function setSettingsDirty(section, dirty) {
    const marker = document.querySelector(`[data-settings-panel="settings-${section}"] .settings-dirty`);
    marker.hidden = !dirty;
    const compactOption = Array.from(document.getElementById('compactSettingsNav')?.options || []).find(option => option.value === 'settings-' + section);
    if (compactOption) {
        const name = marker.parentElement.textContent.trim();
        compactOption.textContent = dirty ? name + ' · не сохранено' : name;
    }
    const anyDirty = Boolean(document.querySelector('.settings-dirty:not([hidden])'));
    if (anyDirty === settingsDirtyReported) return;
    settingsDirtyReported = anyDirty;
    window.__openSpeekInvoke?.('set_settings_dirty', { dirty: anyDirty })
        ?.catch(error => console.warn('Could not update the settings exit guard:', error));
}

function setSettingsFeedback(id, message, error = false) {
    const element = document.getElementById(id);
    element.textContent = message;
    element.classList.toggle('is-error', error);
}

function settingChanges(group) {
    const entries = Object.entries(settingsGroups[group].fields);
    const provider = document.getElementById('textProvider').value;
    return Object.fromEntries(entries.flatMap(([key, id]) => {
        if (group === 'models' && key !== 'text_provider') {
            if (!provider || key.startsWith('ollama_') !== (provider === 'ollama')) return [];
            if (key === 'openrouter_upstream' && provider !== 'openrouter') return [];
        }
        const field = document.getElementById(id);
        const value = field.type === 'checkbox' ? field.checked : field.value;
        return savedValues.has(id) && savedValues.get(id) !== value ? [[key, value]] : [];
    }));
}

function syncSettingsActions() {
    const key = document.getElementById('providerKeyInput').value.trim();
    document.getElementById('saveKeyBtn').disabled = savingSettings || !key;
    document.getElementById('disconnectProviderBtn').disabled = savingSettings;
    let connectionDirty = keyDrafts.size > 0;
    let transcriptionDirty = false;
    for (const [group, { button, section }] of Object.entries(settingsGroups)) {
        const changes = settingChanges(group);
        const dirty = Object.keys(changes).length > 0;
        document.getElementById(button).disabled = savingSettings || !(dirty && (connectionSettings || changes.transcription_mode))
            || document.getElementById(section).hidden
            || (group === 'models' && document.getElementById('textProvider').value === 'ollama'
                && !verifiedOllamaModels.has(document.getElementById('ollamaModel').value));
        if (group === 'models') connectionDirty ||= dirty;
        else transcriptionDirty ||= dirty;
    }
    const options = document.getElementById('modelOptions');
    const changed = id => savedValues.has(id) && savedValues.get(id) !== document.getElementById(id).value;
    options.toggleAttribute('data-pending', !options.hidden && ['modelChat', 'modelReasoning'].some(changed));
    document.getElementById('apiKeysDisclosure').toggleAttribute('data-pending', keyDrafts.size > 0);
    const processing = document.getElementById('processingOptions');
    processing.hidden = ['providerWhisper', 'providerCleanup'].every(id => document.getElementById(id).hidden);
    processing.toggleAttribute('data-pending', ['whisper','cleanup'].some(group => Object.keys(settingChanges(group)).length));
    setSettingsDirty('connection', connectionDirty);
    setSettingsDirty('transcription', transcriptionDirty);
}

// Credentials and consent to use a particular route are separate.
function activeTextProvider(settings) {
    if (settings?.text_provider === 'ollama') return 'ollama';
    return Object.hasOwn(KEY_PROVIDERS, settings?.text_provider) ? settings.text_provider : '';
}

function modelChoices(s, provider) {
    return s?.models_by_provider?.[provider] || [];
}

function syncRouteDraft() {
    const provider = document.getElementById('textProvider').value;
    const local = provider === 'ollama';
    const note = document.getElementById('textProcessingNote');
    if (note) note.textContent = local ? 'Расшифровку обработает ваш сервер Ollama.'
        : provider ? 'Для отчёта или чата текст будет отправлен в ' + KEY_PROVIDERS[provider].name + '.'
        : 'Для отчётов и чата текст не отправляется.';
    document.getElementById('modelOptions').hidden = local || !provider;
    document.getElementById('upstreamField').hidden = provider !== 'openrouter';
    document.getElementById('ollamaAddressField').hidden = !local;
    document.getElementById('ollamaModelField').hidden = !local;
    for (const id of ['modelAnalysisField', 'modelChatField', 'modelReasoningField']) {
        document.getElementById(id).hidden = local || !provider;
    }
    const keyLink = document.getElementById('modelRouteKeyBtn');
    if (keyLink) keyLink.hidden = !Object.hasOwn(KEY_PROVIDERS,provider) || Boolean(connectionSettings?.[provider+'_configured']);
    if (local) return;
    const choices = modelChoices(connectionSettings, provider);
    for (const id of ['modelAnalysis', 'modelChat']) {
        const el = document.getElementById(id);
        const previous = el.value;
        const saved = savedValues.get(id);
        const selected = choices.includes(previous) ? previous : choices.includes(saved) ? saved : '';
        fillModelSelect(el, choices, selected);
        if (!selected) el.value = '';
        if (!provider) {
            fillModelSelect(el, saved ? [saved] : [], saved);
        }
        el.disabled = !provider;
        renderCustomSelectOptions(el);
    }
    const reuse = document.getElementById('reuseAnalysisModel');
    if (reuse) reuse.disabled = !document.getElementById('modelAnalysis').value;
}

let ollamaRequest = 0;
let verifiedOllamaModels = new Set();

function setOllamaOptions(models, selected) {
    const picker = document.getElementById('ollamaModel');
    picker.replaceChildren(new Option('Выберите модель', ''), ...models.map(name => new Option(name, name)));
    // Checking availability must not change the saved choice or mark the form dirty.
    if (selected && !models.includes(selected)) {
        const missing = new Option(selected + ' · недоступна', selected);
        missing.disabled = true;
        picker.appendChild(missing);
    }
    picker.value = selected;
    picker.disabled = !models.length;
    renderCustomSelectOptions(picker);
}

function resetOllama(saved = '') {
    ollamaRequest++;
    verifiedOllamaModels.clear();
    document.getElementById('checkOllama').disabled = false;
    setOllamaOptions(saved ? [saved] : [], saved);
    setSettingsFeedback('ollamaStatus', saved ? 'Сохранённая модель. Нажмите «Проверить», чтобы обновить список.' : 'Запустите Ollama и нажмите «Проверить».');
}

async function checkOllama() {
    const request = ++ollamaRequest;
    const url = document.getElementById('ollamaUrl').value.trim();
    const picker = document.getElementById('ollamaModel');
    const selected = picker.value;
    const button = document.getElementById('checkOllama');
    button.disabled = true;
    verifiedOllamaModels.clear();
    syncSettingsActions();
    setSettingsFeedback('ollamaStatus', 'Проверяем подключение…');
    try {
        const response = await fetch(API_BASE_URL + '/api/ollama/models', {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ url }),
        });
        const data = await response.json();
        if (request !== ollamaRequest) return;
        if (!response.ok || !Array.isArray(data.models)) throw new Error(data.detail || 'Не удалось получить модели Ollama.');
        const models = data.models;
        const missing = selected && !models.includes(selected);
        setOllamaOptions(models, selected || (models.length === 1 ? models[0] : ''));
        verifiedOllamaModels = new Set(models);
        setSettingsFeedback('ollamaStatus', !models.length ? 'Ollama доступна. Скачайте текстовую модель в Ollama и повторите проверку.'
            : missing ? 'Сохранённая модель недоступна. Выберите другую.'
            : 'Сервер Ollama доступен.', Boolean(missing));
    } catch (error) {
        if (request === ollamaRequest) setSettingsFeedback('ollamaStatus', error.message, true);
    } finally {
        if (request === ollamaRequest) {
            button.disabled = false;
            syncSettingsActions();
        }
    }
}

function providerStatus(provider) {
    if (!connectionSettings) return '';
    return connectionSettings[provider + '_configured'] ? 'Ключ подключён' : 'Ключ не добавлен';
}

function renderConnectionRouting() {
    const routing = document.getElementById('connectionRouting');
    routing.hidden = !connectionSettings;
    if (!connectionSettings) return;

    const provider = activeTextProvider(connectionSettings);
    document.getElementById('textProviderRoute').textContent = provider
        ? [provider === 'ollama' ? 'Ваш сервер Ollama' : KEY_PROVIDERS[provider].name, provider === 'openrouter' ? connectionSettings.openrouter_upstream : '', connectionSettings.analysis_model, connectionSettings.analysis_route ? '' : 'маршрут не готов'].filter(Boolean).join(' · ')
        : 'Не выбран. Текст не отправляется.';

    let transcriptionRoute = connectionSettings.local_asr === 'tinyasr' ? 'Локально · TinyASR' : 'Локально · GigaAM';
    if (savedValues.get('transcriptionMode') === CLOUD_TRANSCRIPTION_MODE) {
        transcriptionRoute = connectionSettings.openrouter_configured
            ? 'OpenRouter · Whisper'
            : 'Облако · нужен API-ключ OpenRouter для Whisper';
    }
    document.getElementById('transcriptionProviderRoute').textContent = transcriptionRoute;
}

function renderProviderStatus() {
    if (!selectedKeyProvider) return;
    const saved = connectionSettings?.[selectedKeyProvider + '_configured'];
    const status = document.getElementById('settingsStatus');
    const masked = saved && connectionSettings[selectedKeyProvider + '_key_masked'];
    const description = providerStatus(selectedKeyProvider);
    status.textContent = masked ? `${description} · ${masked}` : description || 'Загружаем настройки ключей…';
    status.classList.toggle('is-ok', Boolean(saved));
    for (const id of ['providerDescription', 'providerKeyHelp', 'saveKeyBtn', 'showKeyToggle', 'keyStorageHelp']) {
        document.getElementById(id).hidden = Boolean(saved);
    }
    document.getElementById('providerKeyInput').closest('label').hidden = Boolean(saved);
    const disconnect = document.getElementById('disconnectProviderBtn');
    disconnect.hidden = !saved;
    disconnect.textContent = 'Отключить ' + KEY_PROVIDERS[selectedKeyProvider].name;


    document.getElementById('providerDescription').textContent = KEY_PROVIDERS[selectedKeyProvider].description;
}

function selectKeyProvider(provider) {
    const config = KEY_PROVIDERS[provider];
    if (!config) return;
    selectedKeyProvider = provider;
    const picker = document.getElementById('keyProvider');
    picker.value = provider;
    syncCustomSelect(picker);
    document.getElementById('providerKeySettings').hidden = false;
    const input = document.getElementById('providerKeyInput');
    input.type = 'password';
    input.value = keyDrafts.get(provider) || '';
    input.placeholder = config.placeholder;
    document.getElementById('providerKeyLabel').textContent = 'API-ключ ' + config.name;
    document.getElementById('providerAccountBtn').textContent = 'Получить ключ ' + config.name;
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
    const previousRevision = connectionSettings?.analysis_route?.revision;
    const routeChanged = connectionSettings && previousRevision !== s.analysis_route?.revision;
    connectionSettings = s;
    document.getElementById('providerModels').hidden = false;
    for (const [key, id] of [['text_provider', 'textProvider'], ['openrouter_upstream', 'openrouterUpstream']]) {
        const el = document.getElementById(id);
        const dirty = savedValues.has(id) && el.value !== savedValues.get(id) && el.value !== applied[key];
        const value = key === 'text_provider' ? activeTextProvider(s) : s[key] || '';
        savedValues.set(id, value);
        if (!dirty) el.value = value;
        if (el.tagName === 'SELECT') syncCustomSelect(el);
    }
    const address = document.getElementById('ollamaUrl');
    const localModel = document.getElementById('ollamaModel');
    if (!savedValues.has(address.id) || applied.text_provider !== undefined || applied.ollama_url !== undefined || applied.ollama_model !== undefined) {
        const url = s.ollama_url || 'http://127.0.0.1:11434';
        if (address.value !== url || localModel.value !== (s.ollama_model || '')) {
            address.value = url;
            resetOllama(s.ollama_model);
        }
        savedValues.set(address.id, url);
        savedValues.set(localModel.id, s.ollama_model || '');
    }
    document.getElementById('providerWhisper').hidden = !s.openrouter_configured;
    cleanup.disabled = !s.analysis_route;
    document.getElementById('providerCleanup').hidden = cleanup.disabled;
    // A provider change is not consent for the new destination; require another cleanup opt-in.
    if (cleanup.disabled || routeChanged || applied.text_provider !== undefined || applied.openrouter_upstream !== undefined || applied.analysis_model !== undefined) {
        localStorage.removeItem(CALL_CLEANUP_STORAGE_KEY);
        savedValues.delete(cleanup.id);
    }
    if (cleanup.disabled || !savedValues.has(cleanup.id)) {
        const enabled = !cleanup.disabled && localStorage.getItem(CALL_CLEANUP_STORAGE_KEY) === 'true';
        setCleanupChecked(enabled, false);
        savedValues.set(cleanup.id, enabled);
    }
    for (const [key, id, fallback] of [['local_asr', 'localAsr', 'gigaam'], ['tinyasr_language', 'tinyAsrLanguage', 'ru']]) {
        const el = document.getElementById(id);
        const dirty = savedValues.has(id) && el.value !== savedValues.get(id) && el.value !== applied[key];
        const selected = s[key] || fallback;
        savedValues.set(id, selected);
        if (!dirty) el.value = selected;
        syncCustomSelect(el);
    }
    const cloud = transcriptionModeSelect.querySelector('option[value="cloud"]');
    cloud.disabled = cloud.hidden = !s.openrouter_configured;
    if (cloud.disabled) {
        transcriptionModeSelect.value = LOCAL_TRANSCRIPTION_MODE;
        if (localStorage.getItem(TRANSCRIPTION_MODE_STORAGE_KEY) === CLOUD_TRANSCRIPTION_MODE) {
            localStorage.setItem(TRANSCRIPTION_MODE_STORAGE_KEY, LOCAL_TRANSCRIPTION_MODE);
        }
        savedValues.set('transcriptionMode', LOCAL_TRANSCRIPTION_MODE);
    }
    syncTranscriptionPreference();
    renderCustomSelectOptions(transcriptionModeSelect);
    renderConnectionRouting();
    renderProviderStatus();
    document.getElementById('settingsFilePath').textContent = s.settings_file || '';

    const fields = [
        ['analysis_model', 'modelAnalysis', el => fillModelSelect(el, s.analysis_models, s.analysis_model)],
        ['chat_model', 'modelChat', el => fillModelSelect(el, s.analysis_models, s.chat_model)],
        ['analysis_reasoning', 'modelReasoning', el => fillReasoningSelect(el, s.reasoning_levels, s.analysis_reasoning)],
        ['transcription_model', 'modelTranscription', el => fillModelSelect(el, s.transcription_models, s.transcription_model)],
    ];
    for (const [key, id, fill] of fields) {
        const select = document.getElementById(id);
        const draft = select.value;
        const changed = savedValues.has(id) && draft !== savedValues.get(id) && draft !== applied[key];
        fill(select);
        savedValues.set(id, select.value);
        if (changed) {
            if (Array.from(select.options).some(option => option.value === draft)) {
                select.value = draft;
            } else {
                const group = Object.values(settingsGroups).find(({ fields }) => fields[key]);
                setSettingsFeedback(group.hint, 'После смены провайдера выбранный вариант недоступен. Выберите другой.', true);
            }
        }
        renderCustomSelectOptions(select);
    }
    syncRouteDraft();
    syncSettingsActions();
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
        if (!selectedKeyProvider) selectKeyProvider(activeTextProvider(settings));
        for (const { hint } of Object.values(settingsGroups)) setSettingsFeedback(hint, '');
    } catch (_) {
        if (connectionSettings !== previousSettings) return;
        retry.hidden = loadError.hidden = false;
        setSettingsFeedback('connectionLoadError', 'Нет связи с локальным сервисом.', true);
        for (const { hint } of Object.values(settingsGroups)) {
            setSettingsFeedback(hint, 'Не удалось загрузить настройки. Повторите загрузку в разделе «Отчёты и чат».', true);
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
    if (!provider || savingSettings) return;
    const input = document.getElementById('providerKeyInput');
    const key = remove ? '' : input.value.trim();
    if (!key && !remove) return;

    const picker = document.getElementById('keyProvider');
    savingSettings = picker.disabled = input.disabled = true;
    syncCustomSelect(picker);
    syncSettingsActions();
    setSettingsFeedback('settingsHint', remove ? `Отключаем ${KEY_PROVIDERS[provider].name}…` : 'Сохраняем ключ…');
    try {
        const change = remove && provider === 'openrouter' ? { disconnect_openrouter: true } : { [provider + '_api_key']: key };
        const settings = await requestSettings(change);
        keyDrafts.delete(provider);
        input.value = '';
        renderSettings(settings);
        document.getElementById('connectionLoadError').hidden = true;
        document.getElementById('retrySettings').hidden = true;
        for (const { hint } of Object.values(settingsGroups)) {
            const status = document.getElementById(hint);
            if (status.textContent.startsWith('Не удалось загрузить настройки')) setSettingsFeedback(hint, '');
        }
        setSettingsFeedback('settingsHint', remove ? `${KEY_PROVIDERS[provider].name} отключён.` : `${KEY_PROVIDERS[provider].name} подключён.`);
    } catch (error) {
        setSettingsFeedback('settingsHint', 'Не удалось сохранить ключ. ' + error.message, true);
    } finally {
        savingSettings = picker.disabled = input.disabled = false;
        syncCustomSelect(picker);
        syncSettingsActions();
    }
}

async function saveSettingGroup(group) {
    const changes = settingChanges(group);
    if (savingSettings || !Object.keys(changes).length || (!connectionSettings && !changes.transcription_mode)) return;
    const { hint } = settingsGroups[group];
    const { transcription_mode: mode, cleanup_transcript: correct, ...settings } = changes;
    const provider = document.getElementById('textProvider').value;
    if (group === 'models' && provider === 'ollama') {
        if (!verifiedOllamaModels.has(document.getElementById('ollamaModel').value)) {
            setSettingsFeedback(hint, 'Проверьте подключение и выберите локальную модель.', true);
            return;
        }
        settings.text_provider = provider;
        settings.ollama_url = document.getElementById('ollamaUrl').value;
        settings.ollama_model = document.getElementById('ollamaModel').value;
    } else if (group === 'models' && provider) {
        if (!document.getElementById('modelAnalysis').value || !document.getElementById('modelChat').value) {
            if (!document.getElementById('modelChat').value) document.getElementById('modelOptions').open = true;
            setSettingsFeedback(hint, 'Выберите модель анализа, затем модель чата или нажмите «Использовать модель анализа».', true);
            return;
        }
    }
    savingSettings = true;
    syncSettingsActions();
    setSettingsFeedback(hint, 'Применяем настройки…');
    try {
        if (correct !== undefined) {
            localStorage.setItem(CALL_CLEANUP_STORAGE_KEY, String(correct));
            savedValues.set(cleanup.id, correct);
        }
        if (mode) {
            localStorage.setItem(TRANSCRIPTION_MODE_STORAGE_KEY, mode);
            savedValues.set('transcriptionMode', mode);
            renderConnectionRouting();
        }
        if (Object.keys(settings).length) renderSettings(await requestSettings(settings), settings);
        setSettingsFeedback(hint, 'Сохранено.');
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

// A search result or direct connection link can point into nested disclosures.
function revealSettingsTarget(target) {
    for (let d = target?.parentElement?.closest('details'); d; d = d.parentElement?.closest('details')) d.open = true;
}

// Do not change consent, credentials or provider while searching for an unavailable option.
function settingsSearchPrerequisite(targetId) {
    if (targetId === 'modelTranscriptionButton') return ['transcription', 'connectOpenRouterForWhisper'];
    if (targetId === 'callTranscriptCleanup' || targetId === 'modelChatButton') return ['connection', 'textProviderButton'];
    if (targetId === 'localAsrButton') return ['transcription', 'transcriptionModeButton'];
    return null;
}

function initSettingsWorkspace() {
    const view = document.querySelector('.settings-view');
    const categories = [...view.querySelectorAll('[data-settings-panel]')];
    const panels = [...view.querySelectorAll('.settings-panel')];

    const compactNav = document.getElementById('compactSettingsNav');
    if (compactNav) {
        for (const category of categories) {
            compactNav.add(new Option(category.textContent.trim(), category.dataset.settingsPanel));
        }
        compactNav.value = categories.find(item => item.hasAttribute('aria-current')).dataset.settingsPanel;
        compactNav.addEventListener('change', () => categories.find(item => item.dataset.settingsPanel === compactNav.value)?.click());
    }
    const search = document.getElementById('settingsSearch');
    const matches = document.getElementById('settingsMatches');
    const topics = [
        ['capture', 'Папка для записей', 'путь аудио сохранение', 'chooseRecordingFolder'],
        ['dictation', 'Диктовка и сочетание клавиш', 'горячие клавиши шорткат', 'nativeShortcut'],
        ['dictation', 'Вставка в активное поле', 'буфер обмена', 'nativeAutoPaste'],
        ['capture', 'Аудио в истории', 'хранить аудио встреч прослушивание реплик библиотека', 'keepPlayback'],
        ['integrations', 'Доступ для ИИ-агентов', 'локальный MCP ассистент ассистенты Codex Claude Code Hermes папки настройки доступа интеграции', 'enableMcp'],
        ['transcription', 'Распознавание речи', 'расшифровка локально облако обработка аудио', 'transcriptionModeTitle'],
        ['connection', 'Подключение провайдера', 'API ключ OpenRouter DeepSeek облачные модели', 'keyProviderButton'],
        ['connection', 'Модели отчётов и чата', 'отчеты ИИ Ollama олама оллама локальные модели обработка текста сервис', 'textProviderButton'],
        ['connection', 'Чат и глубина анализа', 'рассуждения размышления модель чата', 'modelChatButton'],
        ['connection', 'Куда отправляются данные', 'получатель маршрут конфиденциальность', 'connectionRouting'],
        ['transcription', 'Облачная расшифровка', 'Whisper модель аудио', 'modelTranscriptionButton'],
        ['transcription', 'Правка текста', 'исправлять расшифровку', 'callTranscriptCleanup'],
        ['transcription', 'Модель распознавания', 'локальные модели GigaAM TinyASR Telegram скачать лицензии язык', 'localAsrButton'],
        ['reports', 'Шаблоны отчётов', 'редактор анализ', 'settings-reports-title'],
        ['reports', 'Настройки анализа', 'длина объём', 'reportDefaultsTitle'],
        ['general', 'Тема оформления', 'светлая тёмная системная', 'settings-theme-title'],
    ];
    const normalize = value => value.toLowerCase().replaceAll('ё', 'е');
    function clearSearch() {
        search.value = '';
        matches.hidden = true;
        matches.replaceChildren();
    }
    search.addEventListener('input', () => {
        matches.replaceChildren();
        const query = normalize(search.value.trim());
        matches.hidden = !query;
        if (!query) return;
        for (const [section, title, aliases, targetId] of topics) {
            const category = categories.find(item => item.dataset.settingsPanel === 'settings-' + section);
            const words = normalize([title, aliases, category.textContent].join(' '));
            if (!query.split(/\s+/).every(term => words.includes(term))) continue;
            const button = document.createElement('button');
            button.className = 'nav-item';
            button.type = 'button';
            button.textContent = title;
            button.onclick = () => {
                category.click();
                if (targetId === 'keyProviderButton') {
                    const provider = query.includes('deepseek') ? 'deepseek'
                        : query.includes('openrouter') ? 'openrouter'
                        : activeTextProvider(connectionSettings);
                    if (provider) selectKeyProvider(provider);
                }

                let target = document.getElementById(targetId);
                if (target?.closest('[hidden]')) {
                    const prerequisite = settingsSearchPrerequisite(targetId);
                    if (prerequisite) {
                        const [destination, control] = prerequisite;
                        if (section !== destination) categories.find(item => item.dataset.settingsPanel === 'settings-' + destination).click();
                        target = document.getElementById(control);
                    }
                }
                if (target?.tagName === 'DETAILS') target = target.querySelector('summary');
                if (target) revealSettingsTarget(target);
                if (target?.getClientRects().length) {
                    if (!target.matches('input, button, select, summary, [tabindex]')) target.tabIndex = -1;
                    target.focus({preventScroll:true});
                    target.scrollIntoView({ block: 'center' });
                    if (!matchMedia('(prefers-reduced-motion: reduce)').matches) {
                        (target.closest('.settings-row, .settings-field') || target).animate(
                            [{ backgroundColor: 'var(--accent-soft)' }, { backgroundColor: 'transparent' }],
                            { duration: 1200 },
                        );
                    }
                }
            };
            matches.append(button);
        }
        if (!matches.childElementCount) matches.textContent = 'Ничего не найдено';
    });
    search.addEventListener('keydown', event => {
        if (event.isComposing) return;
        if (event.key === 'Escape') clearSearch();
        if (event.key === 'Enter' && !matches.hidden) {
            // Moving focus to a button in keydown must not activate it on the same keystroke.
            event.preventDefault();
            matches.querySelector('button')?.click();
        }
    });

    for (const category of categories) {
        category.addEventListener('click', () => {
            clearSearch();
            const id = category.dataset.settingsPanel;
            if (compactNav) compactNav.value = id;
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
}
