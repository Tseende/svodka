async function requestReportTemplates(suffix = '', options) {
    const response = await fetch(`${API_BASE_URL}/api/report-templates` + suffix, options);
    const data = response.status === 204 ? {} : await response.json().catch(() => ({}));
    if (!response.ok) {
        throw new Error(typeof data.detail === 'string' ? data.detail : 'Не удалось выполнить запрос.');
    }
    return data;
}


function renderReportTemplateOptions(select, templates) {
    const selected = select.value;
    select.querySelectorAll('[data-report-template]').forEach(node => node.remove());
    for (const template of templates) {
        const type = ({ [-2]: 'Arbitrary', [-1]: 'OneOnOne' })[template.id] || `Custom-${template.id}`;
        const option = new Option(template.name, type);
        option.dataset.reportTemplate = String(template.id);
        select.add(option);
    }
    if (Array.from(select.options).some(option => option.value === selected)) select.value = selected;
}

function initReportTemplatePicker(select, refresh) {
    let requestId = 0;
    async function refreshTemplates() {
        const id = ++requestId;
        try {
            const { templates } = await requestReportTemplates();
            if (id !== requestId) return;
            renderReportTemplateOptions(select, templates);
            refresh();
            updatePrimaryActionState();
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
    const editor = document.getElementById('reportTemplateEditor');
    const name = document.getElementById('reportTemplateName');
    const prompt = document.getElementById('reportTemplatePrompt');
    const preview = document.getElementById('reportTemplatePreview');
    const editMode = document.getElementById('reportTemplateEditMode');
    const previewMode = document.getElementById('reportTemplatePreviewMode');
    const create = document.getElementById('newReportTemplate');
    const insertExample = document.getElementById('insertReportTemplateExample');
    const close = document.getElementById('closeReportTemplate');
    const status = document.getElementById('reportTemplateStatus');
    const retry = document.getElementById('retryReportTemplates');
    const example = [
        '## Краткий итог',
        'Опиши главное в двух предложениях.',
        '',
        '## Решения',
        '- Перечисли принятые решения.',
        '',
        '## Следующие шаги',
        '- Для каждого действия укажи ответственного и срок, если их назвали.',
    ].join('\n');
    let templates = [];
    let editingId = '';

    function showPreview(show) {
        prompt.hidden = show;
        preview.hidden = !show;
        editMode.setAttribute('aria-pressed', String(!show));
        previewMode.setAttribute('aria-pressed', String(show));
        if (!show) return;

        const markdown = prompt.value;
        const empty = !markdown.trim();
        preview.classList.toggle('is-empty', empty);
        if (empty) {
            preview.textContent = 'Добавьте текст в редактор, чтобы увидеть разметку.';
            return;
        }

        // Keep links and remote images inert while previewing template instructions.
        const content = document.createElement('template');
        content.innerHTML = renderMarkdown(markdown);
        for (const link of content.content.querySelectorAll('a')) link.replaceWith(...link.childNodes);
        for (const image of content.content.querySelectorAll('img')) image.replaceWith(image.alt);
        preview.replaceChildren(content.content);
    }

    function hasDraft() {
        const template = templates.find(item => String(item.id) === editingId);
        return name.value !== (template?.name || '') || prompt.value !== (template?.prompt || '');
    }

    function openEditor(id) {
        if (fields.disabled || (!editor.hidden && id !== editingId && !canDiscardDraft())) return;
        if (editor.hidden || editingId !== id) {
            editingId = id;
            const template = templates.find(item => String(item.id) === id);
            name.value = template?.name || '';
            prompt.value = template?.prompt || '';
            insertExample.hidden = !!prompt.value.trim();
            setSettingsDirty('reports', false);
        }
        editor.hidden = false;
        document.getElementById('reportTemplateEditorTitle').textContent = id ? 'Редактировать шаблон' : 'Новый шаблон';
        status.textContent = '';
        showPreview(false);
        name.focus();
    }

    function closeEditor() {
        editor.hidden = true;
        editingId = '';
        form.reset();
        setSettingsDirty('reports', false);
        create.focus();
    }

    function renderTemplates() {
        renderReportTemplateOptions(analysisType, templates);
        refreshReportTypeVisibility();
    }

    async function load() {
        retry.hidden = true;
        status.textContent = 'Загружаем шаблоны…';
        try {
            ({ templates } = await requestReportTemplates());
            renderTemplates();
            create.disabled = fields.disabled = false;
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

    prompt.addEventListener('input', () => {
        insertExample.hidden = !!prompt.value.trim();
    });
    insertExample.addEventListener('click', () => {
        if (prompt.value.trim()) return;
        prompt.value = example;
        showPreview(false);
        prompt.dispatchEvent(new Event('input'));
        prompt.focus();
    });

    editMode.addEventListener('click', () => showPreview(false));
    previewMode.addEventListener('click', () => showPreview(true));

    create.addEventListener('click', () => openEditor(''));
    close.addEventListener('click', () => {
        if (canDiscardDraft()) closeEditor();
    });

    form.addEventListener('submit', async event => {
        event.preventDefault();
        if (fields.disabled) return;
        const label = name.value.trim();
        const instructions = prompt.value;
        if (!label) {
            status.textContent = 'Укажите название шаблона.';
            name.focus();
            return;
        }
        if (!instructions.trim()) {
            showPreview(false);
            status.textContent = 'Добавьте структуру или инструкции для итогов встречи.';
            prompt.focus();
            return;
        }
        const id = editingId;
        fields.disabled = true;
        status.textContent = 'Сохраняем шаблон…';
        try {
            const { template } = await requestReportTemplates(id ? `/${id}` : '', {
                method: id ? 'PUT' : 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ name: label, prompt: instructions }),
            });
            templates = id ? templates.map(item => item.id === template.id ? template : item) : [...templates, template];
            renderTemplates();
            closeEditor();
            status.textContent = 'Шаблон сохранён.';
            void window.__openSpeekReportTemplatesChanged();
        } catch (error) {
            status.textContent = `Не удалось сохранить шаблон. ${error.message}`;
        } finally {
            fields.disabled = false;
        }
    });

    async function deleteTemplate(id) {
        const template = templates.find(item => String(item.id) === id);
        if (!template || fields.disabled || !window.confirm(`Удалить шаблон «${template.name}»?`)) return;
        fields.disabled = true;
        status.textContent = 'Удаляем шаблон…';
        try {
            await requestReportTemplates(`/${id}`, { method: 'DELETE' });
            templates = templates.filter(item => String(item.id) !== id);
            renderTemplates();
            if (editingId === id) closeEditor();
            status.textContent = 'Шаблон удалён.';
            void window.__openSpeekReportTemplatesChanged();
        } catch (error) {
            status.textContent = `Не удалось удалить шаблон. ${error.message}`;
        } finally {
            fields.disabled = false;
        }
    }

    document.getElementById('reportTypeOptions').addEventListener('click', event => {
        const button = event.target.closest('button[data-template-action]');
        if (!button || fields.disabled) return;
        const id = button.dataset.templateId;
        if (button.dataset.templateAction === 'delete') {
            void deleteTemplate(id);
            return;
        }
        openEditor(id);
    });

    retry.addEventListener('click', load);
    void load();
}
