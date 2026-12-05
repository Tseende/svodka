async function requestReportTemplates(suffix = '', options) {
    const response = await fetch(`${API_BASE_URL}/api/report-templates` + suffix, options);
    const data = response.status === 204 ? {} : await response.json().catch(() => ({}));
    if (!response.ok) {
        throw new Error(typeof data.detail === 'string' ? data.detail : 'Не удалось выполнить запрос.');
    }
    return data;
}


function renderReportTemplateOptions(select, templates, menu) {
    const selected = select.value;
    select.querySelectorAll('[data-report-template]').forEach(node => node.remove());
    menu?.querySelectorAll('[data-report-template]').forEach(node => node.remove());
    for (const template of templates) {
        const type = `Custom-${template.id}`;
        const option = new Option(template.name, type);
        option.dataset.reportTemplate = '';
        select.add(option);
        if (menu) {
            const button = document.createElement('button');
            button.type = 'button';
            button.className = 'custom-select-option';
            button.dataset.value = type;
            button.dataset.reportTemplate = '';
            button.textContent = template.name;
            menu.appendChild(button);
        }
    }
    if (Array.from(select.options).some(option => option.value === selected)) select.value = selected;
}

function initReportTemplatePicker(select, refresh) {
    const menu = document.querySelector('[data-select-target="analysisType"] .custom-select-menu');
    let requestId = 0;
    async function refreshTemplates() {
        const id = ++requestId;
        try {
            const { templates } = await requestReportTemplates();
            if (id !== requestId) return;
            renderReportTemplateOptions(select, templates, menu);
            refresh();
        } catch (error) {
            console.warn('Не удалось загрузить шаблоны для анализа.', error);
        }
    }
    document.addEventListener('report-templates-changed', refreshTemplates);
    void refreshTemplates();
}

function initReportTemplateEditor() {
    const form = document.getElementById('reportTemplateForm');
    const fields = document.getElementById('reportTemplateFields');
    const choice = document.getElementById('reportTemplateChoice');
    const name = document.getElementById('reportTemplateName');
    const prompt = document.getElementById('reportTemplatePrompt');
    const create = document.getElementById('newReportTemplate');
    const remove = document.getElementById('deleteReportTemplate');
    const status = document.getElementById('reportTemplateStatus');
    const retry = document.getElementById('retryReportTemplates');
    let templates = [];

    function hasDraft() {
        const template = templates.find(item => String(item.id) === editingId);
        return name.value !== (template?.name || '') || prompt.value !== (template?.prompt || '');
    }

    let editingId = '';
    function fillEditor() {
        editingId = choice.value;
        const template = templates.find(item => String(item.id) === choice.value);
        name.value = template?.name || '';
        prompt.value = template?.prompt || '';
        create.hidden = !template;
        remove.hidden = !template;
        setSettingsDirty('reports', false);
    }

    function renderTemplates(editingId = '') {
        renderReportTemplateOptions(analysisType, templates);
        refreshReportTypeVisibility();
        choice.replaceChildren(new Option('Новый шаблон', ''), ...templates.map(template => new Option(template.name, template.id)));
        choice.value = String(editingId);
        fillEditor();
    }

    async function load() {
        retry.hidden = true;
        status.textContent = 'Загружаем шаблоны…';
        try {
            ({ templates } = await requestReportTemplates());
            renderTemplates();
            fields.disabled = false;
            status.textContent = '';
        } catch (error) {
            status.textContent = `Не удалось загрузить шаблоны. ${error.message}`;
            retry.hidden = false;
        }
    }

    function canDiscardDraft() {
        return !hasDraft() || window.confirm('Сбросить несохранённые изменения шаблона?');
    }

    for (const input of [name, prompt]) {
        input.addEventListener('input', () => setSettingsDirty('reports', hasDraft()));
    }

    choice.addEventListener('change', () => {
        if (!canDiscardDraft()) {
            choice.value = editingId;
            return;
        }
        status.textContent = '';
        fillEditor();
    });
    create.addEventListener('click', () => {
        if (!canDiscardDraft()) return;
        choice.value = '';
        status.textContent = '';
        fillEditor();
        name.focus();
    });

    form.addEventListener('submit', async event => {
        event.preventDefault();
        if (fields.disabled) return;
        const label = name.value.trim();
        const instructions = prompt.value.trim();
        if (!label || !instructions) {
            status.textContent = 'Заполните название и промпт.';
            return;
        }
        const id = choice.value;
        fields.disabled = true;
        status.textContent = 'Сохраняем шаблон…';
        try {
            const { template } = await requestReportTemplates(id ? `/${id}` : '', {
                method: id ? 'PUT' : 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ name: label, prompt: instructions }),
            });
            templates = id ? templates.map(item => item.id === template.id ? template : item) : [...templates, template];
            renderTemplates(template.id);
            status.textContent = 'Шаблон сохранён.';
            void window.__openSpeekReportTemplatesChanged();
        } catch (error) {
            status.textContent = `Не удалось сохранить шаблон. ${error.message}`;
        } finally {
            fields.disabled = false;
        }
    });

    remove.addEventListener('click', async () => {
        const id = choice.value;
        if (!id || fields.disabled || !window.confirm(`Удалить шаблон «${name.value}»?`)) return;
        fields.disabled = true;
        status.textContent = 'Удаляем шаблон…';
        try {
            await requestReportTemplates(`/${id}`, { method: 'DELETE' });
            templates = templates.filter(item => String(item.id) !== id);
            renderTemplates();
            status.textContent = 'Шаблон удалён.';
            void window.__openSpeekReportTemplatesChanged();
        } catch (error) {
            status.textContent = `Не удалось удалить шаблон. ${error.message}`;
        } finally {
            fields.disabled = false;
        }
    });

    retry.addEventListener('click', load);
    void load();
}
