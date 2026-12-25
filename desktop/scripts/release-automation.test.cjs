const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const { test } = require('node:test');
const { installers } = require('./release-assets.cjs');
const { render, bilingual } = require('./release-notes/index.cjs');
const { parseSummary } = require('./release-notes/summarize.cjs');
const { syncReadmes } = require('./release-readme.cjs');

const repository = 'Tseende/svodka';
const tag = 'v1.10.0';
const previous = 'v1.9.0';
const notes = [{ ru: 'Добавили поиск по настройкам.', en: 'Added search to settings.' }];
const files = installers(repository, tag);

function sandbox(t) {
    const dir = fs.mkdtempSync(join(tmpdir(), 'svodka-release-'));
    t.after(() => fs.rmSync(dir, { force: true, recursive: true }));
    return dir;
}

test('generate a bilingual draft from the previous published stable ancestor, including offline translation', t => {
    const cwd = sandbox(t);
    const git = (...args) => execFileSync('git', args, { cwd, stdio: 'pipe' });
    git('init', '--quiet');
    git('config', 'user.name', 'Release test');
    git('config', 'user.email', 'release@example.org');
    git('config', 'commit.gpgSign', 'false');
    git('config', 'tag.gpgSign', 'false');
    fs.mkdirSync(join(cwd, 'desktop'));
    function commit(subject, body = '') {
        fs.appendFileSync(join(cwd, 'desktop', 'app.js'), subject + '\n');
        git('add', 'desktop');
        git('commit', '-qm', subject, '-m', body);
    }
    commit('Obsolete change');
    git('tag', previous);
    commit('feat(ui): Added search to settings (#34)');
    git('tag', 'v1.9.1'); // Unpublished draft
    commit('fix: Исправлена запись звука на Mac');
    commit('test: check mocks');
    commit('chore(release): bump version');
    commit('Internal title', 'Release-Note-Ru: Можно сохранить запись.\nRelease-Note-En: You can save the recording.');
    git('tag', tag);
    fs.writeFileSync(join(cwd, 'published'), 'v1.0.0\nv1.9.0\nv1.9.2-beta\nv1.11.0\n');
    execFileSync(process.execPath, [join(__dirname, 'release-notes/index.cjs'), 'published', 'notes.md'], {
        cwd, env: { ...process.env, GITHUB_REF_NAME: tag, OPENSPEEK_RELEASE_REPO: repository, OPENSPEEK_SIGN_OS: '' },
    });
    const output = fs.readFileSync(join(cwd, 'notes.md'), 'utf8');
    const [ru, en] = output.split(`## What’s new in ${tag}`);
    assert.match(ru, /^## Что нового в v1\.10\.0/);
    assert.match(ru, /поиск/i);
    assert.match(en, /record/i);
    assert.match(ru, /Можно сохранить запись\./);
    assert.match(en, /You can save the recording\./);
    assert.match(output, /compare\/v1\.9\.0\.\.\.v1\.10\.0/);
    assert.doesNotMatch(output, /Obsolete|mocks|Internal title|bump version|#34/);
    for (const section of [ru, en]) {
        assert.equal(section.match(/^- /gm).length, 3);
        for (const { url } of files) assert.equal(section.split(url).length, 2);
    }
});

test('accept only bilingual, bounded, plain-text summaries and keep manual pairs verbatim', async () => {
    assert.deepEqual(parseSummary(JSON.stringify(notes), 1), notes);
    assert.deepEqual(parseSummary(JSON.stringify(notes) + ' [end of text]\n', 1), notes);
    for (const invalid of [[], [...notes, ...notes], [{ ru: 'Hello', en: 'Hello' }],
        [{ ru: 'Поиск', en: 'https://example.org' }], [{ en: 'No translation' }]]) {
        assert.throws(() => parseSummary(JSON.stringify(invalid), 1));
    }
    assert.deepEqual(await bilingual(notes, 'unused'), notes);
});

test('if the summary engine fails, keep the source and translate missing text locally', async t => {
    const warn = t.mock.method(console, 'warn', () => {});
    const [note] = await bilingual([{ priority: 1, en: 'Added search to settings.' }], sandbox(t));
    assert.equal(warn.mock.callCount(), 1);
    assert.equal(note.en, 'Added search to settings.');
    assert.match(note.ru, /поиск/i);
});

test('first release, plain-text subjects, and OS signing hints', () => {
    const signed = render({ repository, tag, signed: true, notes: [{ ru: '@team', en: '[click](url) <img>' }] });
    assert.doesNotMatch(signed, /compare\/|do not have|не подписаны|\[click\]\(url\)|<img>/);
    assert.ok(signed.includes('\\@team'));
    assert.match(signed, /signed=true macos=/);
    const unsigned = render({ repository, tag, signed: false, notes });
    assert.match(unsigned, /не подписаны/);
    assert.match(unsigned, /do not have OS-level/);
});

function releaseFixture(t) {
    const root = sandbox(t);
    const source = join(__dirname, '../..');
    const paths = ['README.md', 'README.en.md', ...files.map(f => `docs/images/download-${f.button}.svg`)];
    fs.mkdirSync(join(root, 'docs/images'), { recursive: true });
    for (const file of paths) fs.copyFileSync(join(source, file), join(root, file));
    const read = () => paths.map(file => fs.readFileSync(join(root, file), 'utf8'));
    const release = {
        tag_name: tag, draft: false, prerelease: false, published_at: '2026-01-01',
        body: render({ repository, tag, notes, signed: false }),
        assets: files.map(({ name, url }, i) => ({
            name, browser_download_url: url, size: (81 + i) * 1_000_000 + 100, state: 'uploaded',
        })),
    };
    return { root, release, read };
}

test('README links, signing notice, size range and SVG sizes follow the uploaded files exactly once', t => {
    const { root, release, read } = releaseFixture(t);
    syncReadmes(root, repository, release);
    const first = read();
    for (const text of first.slice(0, 2)) {
        for (const file of files) assert.equal(text.split(file.url).length, 2);
        assert.equal(text.match(/\/releases\/download\//g).length, 3);
        assert.ok(text.includes(`/releases/tag/${tag}`));
    }
    assert.match(first[0], /без подписи/);
    assert.match(first[0], /81–83 МБ/);
    assert.match(first[1], /81 to 83 MB/);
    first.slice(2).forEach((svg, i) => assert.equal(svg.split(`${81 + i} MB`).length, 3));
    syncReadmes(root, repository, release);
    assert.deepEqual(read(), first);
    release.body = render({ repository, tag, notes, signed: true });
    syncReadmes(root, repository, release);
    assert.doesNotMatch(read()[1], /Unsigned v/);
});

test('refuse drafts, prereleases and missing, empty or misdirected installers before touching any file', t => {
    const { root, release, read } = releaseFixture(t);
    const before = read();
    for (const change of [{ draft: true }, { prerelease: true }, { tag_name: 'v1.10.0-rc.1' },
        { assets: release.assets.slice(0, 2) }, ...[{ size: 0 }, { state: 'new' }, { browser_download_url: 'https://example.org' }]
            .map(patch => ({ assets: [{ ...release.assets[0], ...patch }, ...release.assets.slice(1)] }))]) {
        assert.throws(() => syncReadmes(root, repository, { ...release, ...change }));
        assert.deepEqual(read(), before);
    }
});
