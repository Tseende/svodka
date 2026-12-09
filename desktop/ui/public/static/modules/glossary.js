function initGlossaryEditor() {
    const form = document.getElementById('glossaryForm');
    const fields = document.getElementById('glossaryFields');
    const entries = document.getElementById('glossaryEntries');
    const empty = document.getElementById('glossaryEmpty');
    const add = document.getElementById('glossaryAdd');
    const save = document.getElementById('glossarySave');
    const status = document.getElementById('glossaryStatus');
    const retry = document.getElementById('glossaryRetry');
    const url = `${API_BASE_URL}/api/glossary`;

    const clean = text => text.trim().replace(/\s+/gu, ' ');

    function setStatus(message, failed = false) {
        status.textContent = message;
        status.classList.toggle('is-error', failed);
    }

    let savedSnapshot;

    function snapshot() {
        return JSON.stringify(Array.from(entries.children, row => [
            clean(row.querySelector('input').value),
            row.querySelector('textarea').value.split(/\r?\n/u).map(clean).filter(Boolean),
        ]).filter(([term, aliases]) => term || aliases.length));
    }

    function changed() {
        save.disabled = snapshot() === savedSnapshot;
        setSettingsDirty('glossary', !save.disabled);
        add.disabled = entries.childElementCount >= 2000;
        empty.hidden = entries.childElementCount > 0;
        setStatus('');
    }

    function appendEntry({ correct = '', wrong = [] } = {}) {
        const row = document.createElement('div');
        row.className = 'glossary-entry';
        const termLabel = document.createElement('label');
        termLabel.className = 'settings-field';
        const term = document.createElement('input');
        term.type = 'text';
        term.required = true;
        term.maxLength = 120;
        term.value = correct;
        term.spellcheck = false;
        termLabel.append('Правильное написание', term);
        const aliasesLabel = document.createElement('label');
        aliasesLabel.className = 'settings-field';
        const aliases = document.createElement('textarea');
        aliases.rows = 2;
        aliases.spellcheck = false;
        aliases.placeholder = 'Каждый вариант с новой строки';
        aliases.value = wrong.join('\n');
        aliasesLabel.append('Что заменять', aliases);
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'btn btn-quiet btn-small';
        remove.textContent = 'Удалить';
        remove.setAttribute('aria-label', correct ? `Удалить термин «${correct}»` : 'Удалить новый термин');
        term.addEventListener('input', () => {
            remove.setAttribute('aria-label', term.value ? `Удалить термин «${term.value}»` : 'Удалить новый термин');
        });
        remove.addEventListener('click', () => {
            const next = row.nextElementSibling || row.previousElementSibling;
            row.remove();
            changed();
            (next?.querySelector('input') || add).focus();
        });
        row.append(termLabel, aliasesLabel, remove);
        entries.appendChild(row);
        return term;
    }

    function render(saved) {
        entries.replaceChildren();
        saved.forEach(appendEntry);
        empty.hidden = saved.length > 0;
        add.disabled = saved.length >= 2000;
        save.disabled = true;
        savedSnapshot = snapshot();
        setSettingsDirty('glossary', false);
    }

    async function request(init) {
        const response = await fetch(url, init);
        const data = await response.json().catch(() => ({}));
        if (!response.ok || !Array.isArray(data.entries)) throw new Error(data.detail || `HTTP ${response.status}`);
        return data.entries;
    }

    async function load() {
        fields.disabled = true;
        retry.hidden = true;
        setStatus('Загружаем словарь…');
        try {
            render(await request());
            fields.disabled = false;
            setStatus('');
        } catch (error) {
            retry.hidden = false;
            setStatus(`Не удалось загрузить словарь. ${error.message}`, true);
        }
    }

    entries.addEventListener('input', changed);
    retry.addEventListener('click', () => void load());
    add.addEventListener('click', () => {
        appendEntry().focus();
        changed();
    });
    form.addEventListener('submit', async event => {
        event.preventDefault();
        if (fields.disabled || save.disabled) return;
        const terms = new Set();
        const aliasesByTerm = new Map();
        const payload = [];
        for (const row of entries.children) {
            const termField = row.querySelector('input');
            const aliasesField = row.querySelector('textarea');
            const correct = clean(termField.value);
            const key = correct.toLowerCase();
            const wrong = aliasesField.value.split(/\r?\n/u).map(clean).filter(Boolean);
            if (!key || terms.has(key)) {
                setStatus(!key ? 'Укажите правильное написание.' : `Термин «${correct}» уже есть в словаре.`, true);
                termField.focus();
                return;
            }
            if (wrong.length > 20 || wrong.some(alias => [...alias].length > 80)) {
                setStatus('Укажите до 20 вариантов длиной до 80 символов каждый.', true);
                aliasesField.focus();
                return;
            }
            for (const alias of wrong) {
                const previous = aliasesByTerm.get(alias.toLowerCase());
                if (previous && previous !== key) {
                    setStatus(`Вариант «${alias}» указан у нескольких терминов.`, true);
                    aliasesField.focus();
                    return;
                }
                aliasesByTerm.set(alias.toLowerCase(), key);
            }
            terms.add(key);
            payload.push({ correct, wrong });
        }
        fields.disabled = true;
        setStatus('Сохраняем словарь…');
        try {
            const saved = await request({
                method: 'PUT',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ entries: payload }),
            });
            render(saved);
            setStatus('Словарь сохранён.');
        } catch (error) {
            setStatus(`Не удалось сохранить словарь. ${error.message}`, true);
        } finally {
            fields.disabled = false;
        }
    });
    void load();
}
