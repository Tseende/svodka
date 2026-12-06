(function initHistoryUtils(root, factory) {
    const api = factory();
    if (typeof module === 'object' && module.exports) {
        module.exports = api;
    }
    root.OpenSpeekHistoryUtils = api;
    root.RMbotHistoryUtils = api;
}(typeof globalThis !== 'undefined' ? globalThis : this, function createHistoryUtils() {
    const MAX_AUTO_TITLE = 70;
    const GENERIC_FILENAME = /^(recording|record|audio|call|rec|untitled|blob)([\s._-]?\d*)$/i;
    const MONTHS = [
        'Январь', 'Февраль', 'Март', 'Апрель', 'Май', 'Июнь',
        'Июль', 'Август', 'Сентябрь', 'Октябрь', 'Ноябрь', 'Декабрь',
    ];
    const TYPE_LABELS = {
        Arbitrary: 'Произвольный',
        OneOnOne: 'Встреча один на один',
        TranscriptCleanup: 'Правка расшифровки',
        Planned: 'Плановый',
        PlannedV2: 'Плановый 2.0',
        Reverse: 'Подготовка к встрече',
        Startup_First: 'Старт — первый звонок',
        Startup_Followup: 'Старт — последующие звонки',
    };
    const LENGTH_LABELS = {
        Bullet: 'Буллиты', Short: 'Коротко', Medium: 'Средне', Long: 'Подробно', Standard: 'Адаптивно',
    };

    function stripMarkdown(line) {
        return String(line || '')
            .replace(/^[\s#>*\-–—•`_|]+/, '')
            .replace(/[*_`]+/g, '')
            .replace(/\s+/g, ' ')
            .trim();
    }

    // Older reports may begin with a generic heading that adds nothing to the title.
    const BOILERPLATE_LINE = /^(зона\s+отч[её]та|отч[её]т)\s*[:.]?$/i;

    function usefulLines(text) {
        return String(text || '').split('\n').map(stripMarkdown).filter((line) => line && !BOILERPLATE_LINE.test(line));
    }

    function firstUsefulLine(text) {
        return usefulLines(text)[0] || '';
    }

    function clip(text, max) {
        return text.length > max ? text.slice(0, max - 1).trimEnd() + '…' : text;
    }

    function parseTimestamp(value) {
        if (value instanceof Date) return value;
        const date = new Date(String(value || '').replace(' ', 'T'));
        return Number.isNaN(date.getTime()) ? null : date;
    }

    function formatDateTime(value) {
        const date = parseTimestamp(value);
        return date ? date.toLocaleString('ru-RU', { day: 'numeric', month: 'long', hour: '2-digit', minute: '2-digit' }) : '';
    }

    // Custom title > meaningful file name > first line of the report > date.
    function deriveTitle(item) {
        const custom = String(item?.title || '').trim();
        if (custom) return { text: custom, source: 'custom' };

        const fileName = String(item?.original_filename || '').replace(/\.[^./\\]+$/, '').trim();
        if (fileName && !GENERIC_FILENAME.test(fileName)) {
            return { text: clip(fileName, MAX_AUTO_TITLE), source: 'file' };
        }

        let line = firstUsefulLine(item?.preview || item?.analysis_result);
        if (item?.transcription_only) line = line.replace(/^\[\d{2,}:\d{2}:\d{2}\]\s*/, '');
        line = line.replace(/[\s.:;]+$/, '');
        if (line) return { text: clip(line, MAX_AUTO_TITLE), source: 'report' };

        const when = formatDateTime(item?.timestamp);
        const kind = item?.transcription_only ? 'Расшифровка' : 'Анализ';
        return { text: when ? `${kind} от ${when}` : kind, source: 'date' };
    }

    // One-line snippet for the list: the report text without the part used as a title.
    function snippet(item, titleInfo, max = 160) {
        const lines = usefulLines(item?.preview);
        const rest = titleInfo?.source === 'report' ? lines.slice(1) : lines;
        return clip(rest.join(' · '), max);
    }

    function startOfDay(date) {
        return new Date(date.getFullYear(), date.getMonth(), date.getDate());
    }

    function groupLabel(value, now = new Date()) {
        const date = parseTimestamp(value);
        if (!date) return 'Ранее';
        const days = Math.round((startOfDay(now) - startOfDay(date)) / 86400000);
        if (days <= 0) return 'Сегодня';
        if (days === 1) return 'Вчера';
        const sameYear = date.getFullYear() === now.getFullYear();
        return `${MONTHS[date.getMonth()]}${sameYear ? '' : ' ' + date.getFullYear()}`;
    }

    function formatTime(value) {
        const date = parseTimestamp(value);
        return date ? date.toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' }) : '';
    }

    function formatDay(value) {
        const date = parseTimestamp(value);
        return date ? date.toLocaleDateString('ru-RU', { day: 'numeric', month: 'short' }) : '';
    }

    function typeLabel(type) { return TYPE_LABELS[type] || type || ''; }
    function lengthLabel(mode) { return LENGTH_LABELS[mode] || mode || ''; }

    return {
        deriveTitle,
        snippet,
        groupLabel,
        formatTime,
        formatDay,
        formatDateTime,
        typeLabel,
        lengthLabel,
        MAX_AUTO_TITLE,
    };
}));
