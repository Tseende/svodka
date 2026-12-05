const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const themeScript = fs.readFileSync('public/static/modules/theme.js', 'utf8');
const layout = fs.readFileSync('app/layout.tsx', 'utf8');
const initialAppearance = layout.match(/const initialAppearance = `([\s\S]*?)`;/)[1];
const themeKey = 'openspeek.theme';

function createWindow(preferences, systemDark, hasSelect = false) {
    const listeners = new Map();
    const nativeThemes = [];
    const select = hasSelect ? { value: '' } : null;
    const root = { dataset: {} };
    const query = {
        matches: systemDark,
        addEventListener(event, callback) {
            listeners.set(event, callback);
        },
    };
    const matchMedia = media => {
        assert.equal(media, '(prefers-color-scheme: dark)');
        return query;
    };
    const context = vm.createContext({
        document: { documentElement: root, getElementById: () => select },
        navigator: { platform: 'MacIntel' },
        localStorage: {
            getItem: key => preferences.get(key) ?? null,
            setItem: (key, value) => preferences.set(key, value),
        },
        matchMedia,
        window: {
            matchMedia,
            addEventListener: (event, callback) => listeners.set(event, callback),
            __openSpeekInvoke: async (command, { dark }) => {
                assert.equal(command, 'sync_window_theme');
                nativeThemes.push(dark);
            },
        },
    });
    vm.runInContext(initialAppearance, context);
    const firstTheme = root.dataset.theme;
    vm.runInContext(themeScript, context);
    vm.runInContext('applyTheme(getPreferredTheme())', context);

    return {
        firstTheme,
        root,
        select,
        nativeThemes,
        setPreference: preference => context.setThemePreference(preference),
        updateFromStorage: key => listeners.get('storage')({ key }),
        setSystemTheme(dark) {
            query.matches = dark;
            listeners.get('change')();
        },
    };
}

test('defaults to the system appearance on first paint and follows changes', () => {
    for (const dark of [false, true]) {
        const preferences = new Map();
        const app = createWindow(preferences, dark, true);
        assert.equal(app.firstTheme, dark ? 'dark' : 'light');
        assert.equal(app.select.value, 'system');
        assert.equal(app.root.dataset.theme, app.firstTheme);
        assert.deepEqual(app.nativeThemes, [null]);
        app.setSystemTheme(!dark);
        assert.equal(app.root.dataset.theme, dark ? 'light' : 'dark');
        assert.equal(app.select.value, 'system');
        assert.equal(preferences.has(themeKey), false);
    }
});

test('shares the saved preference across windows and keeps it across restarts', () => {
    const preferences = new Map();
    const main = createWindow(preferences, true);
    const settings = createWindow(preferences, true, true);
    settings.setPreference('light');
    main.updateFromStorage(themeKey);
    for (const window of [main, settings]) {
        assert.equal(window.root.dataset.theme, 'light');
        assert.equal(window.nativeThemes.at(-1), false);
        window.setSystemTheme(false);
        window.setSystemTheme(true);
        assert.equal(window.root.dataset.theme, 'light');
    }
    assert.equal(createWindow(preferences, true).firstTheme, 'light');

    settings.setPreference('system');
    main.updateFromStorage(themeKey);
    assert.equal(preferences.get(themeKey), 'system');
    for (const window of [main, settings]) {
        assert.equal(window.nativeThemes.at(-1), null);
        assert.equal(window.root.dataset.theme, 'dark');
        window.setSystemTheme(false);
        assert.equal(window.root.dataset.theme, 'light');
    }
    assert.equal(settings.select.value, 'system');
    assert.equal(createWindow(preferences, true, true).select.value, 'system');
});

test('preserves a legacy explicit theme and falls back to system for an invalid value', () => {
    const preferences = new Map([['rmbot.theme', 'dark']]);
    const app = createWindow(preferences, false, true);
    assert.equal(app.firstTheme, 'dark');
    assert.equal(app.select.value, 'dark');
    assert.deepEqual(app.nativeThemes, [true]);

    preferences.set(themeKey, 'invalid');
    app.updateFromStorage(themeKey);
    assert.equal(app.select.value, 'system');
    assert.equal(app.root.dataset.theme, 'light');
});
