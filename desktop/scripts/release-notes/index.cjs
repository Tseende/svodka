const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const { summarize } = require('./summarize.cjs');
const { stableTag, installers } = require('../release-assets.cjs');
const { minimumSystemVersion } = require('../../src-tauri/tauri.bundle.conf.json').bundle.macOS;

const git = (...args) => execFileSync('git', args, { encoding: 'utf8' });

// Tags alone include unpublished drafts. Intersect the tag history with GitHub's stable releases.
function previousTag(tag, published) {
    if (!stableTag.test(tag)) throw new Error('Expected a stable tag.');
    const tags = git('tag', '--merged', tag, '--sort=-version:refname', '--list', 'v*.*.*').split('\n');
    if (!tags.includes(tag)) throw new Error('Release tag missing from checkout.');
    return tags.slice(tags.indexOf(tag) + 1).find(t => stableTag.test(t) && published.has(t));
}

function oneLine(text) {
    return text.replace(/[\p{Cc}\p{Cf}\s]+/gu, ' ').trim().slice(0, 250);
}

function changes(range, includeMaintenance = false) {
    const format = '%s%x00%(trailers:key=Release-Note-Ru,valueonly,unfold)%x00%(trailers:key=Release-Note-En,valueonly,unfold)';
    const paths = includeMaintenance ? [] : ['desktop',
        ':(exclude,glob)desktop/scripts/**', ':(exclude,glob)desktop/**/tests/**', ':(exclude,glob)desktop/**/tests.rs',
        ':(exclude,glob)desktop/**/*.test.*', ':(exclude,glob)desktop/**/*.md'];
    const log = git('log', '--no-merges', '-z', `--format=${format}`, range, '--', ...paths);
    const fields = log.split('\0');
    const notes = new Map();
    for (let i = 0; i + 2 < fields.length; i += 3) {
        const [subject, ru, en] = fields.slice(i, i + 3).map(oneLine);
        if (ru || en) {
            notes.set(ru || en, { ru, en, priority: 0 });
            continue;
        }
        if (/^(?:chore\(release\):|bump (?:version|svodka)|release svodka|merge |fixup!|squash!)/i.test(subject)) continue;
        const kind = subject.match(/^(feat|fix|perf|chore|test|ci|docs|style|build|refactor)(?:\([^)]*\))?!?:\s*/i);
        const feature = kind && /^(feat|fix|perf)$/i.test(kind[1]);
        const text = subject.slice(kind?.[0].length || 0).replace(/ \(#\d+\)$/, '');
        if (!text || notes.has(text)) continue;
        if (!includeMaintenance && !feature && (kind || /\b(?:tests?|fixtures?|clippy)\b/i.test(text))) continue;
        const lang = /[а-яё]/i.test(text) ? 'ru' : 'en';
        const priority = feature ? 1 : 2;
        notes.set(text, { [lang]: text[0].toUpperCase() + text.slice(1), priority });
    }
    if (!notes.size && !includeMaintenance) return changes(range, true);
    return [...notes.values()].sort((a, b) => a.priority - b.priority);
}

async function bilingual(changes, modelDir) {
    // Keep authors' wording. Only group subjects that don't have explicit release notes.
    const manual = changes.filter(note => !note.priority);
    const subjects = changes.filter(note => note.priority).slice(0, 24).map(note => note.en || note.ru);
    let notes = changes.slice(0, 12);
    if (modelDir && subjects.length && manual.length < 12) {
        try {
            notes = [...manual, ...summarize(modelDir, subjects)].slice(0, 12);
        } catch {
            console.warn('::warning::Could not summarize commits. Translating individual subjects instead.');
        }
    }
    for (const [from, to] of [['en', 'ru'], ['ru', 'en']]) {
        const missing = notes.filter(note => !note[to]);
        if (!missing.length) continue;
        const translate = require('./translate.cjs');
        const result = await translate(missing.map(note => note[from]), from, to);
        missing.forEach((note, i) => {
            note[to] = oneLine(result[i]);
            if (!note[to]) throw new Error(`Empty ${to} release note.`);
        });
    }
    return notes;
}

// Commit subjects are plain text, never Markdown, HTML, mentions or workflow instructions.
function bullet(text) {
    return '- ' + oneLine(text).replace(/[\\`*_~[\]<>@#&|!]/g, '\\$&');
}

function render({ repository, tag, previous, notes, signed }) {
    const links = installers(repository, tag)
        .map(({ label, installer, url }) => `[${label} (${installer})](${url})`).join(' · ');
    const sections = [
        `## Что нового в ${tag}`,
        notes.map(note => bullet(note.ru)).join('\n'),
        `**Установщики** · ${links}. Для Mac нужна macOS ${minimumSystemVersion} или новее.`,
        signed ? 'Пакеты автообновления подписаны отдельно.' :
            'Установщики не подписаны сертификатами Apple и Windows. Пакеты автообновления подписаны отдельно.',
        `## What’s new in ${tag}`,
        notes.map(note => bullet(note.en)).join('\n'),
        `**Installers** · ${links}. macOS ${minimumSystemVersion} or newer is required.`,
        signed ? 'Auto-update packages are signed separately.' :
            'The macOS and Windows installers do not have OS-level code signatures. Auto-update packages are signed separately.',
    ];
    if (previous) sections.push(`[Все изменения / Full changelog](https://github.com/${repository}/compare/${previous}...${tag})`);
    sections.push(`<!-- svodka:installers signed=${signed} macos=${minimumSystemVersion} -->`);
    return sections.join('\n\n') + '\n';
}

async function main() {
    const { GITHUB_REF_NAME: tag, OPENSPEEK_RELEASE_REPO: repository, OPENSPEEK_SIGN_OS } = process.env;
    const published = new Set(fs.readFileSync(process.argv[2], 'utf8').trim().split(/\s+/));
    const previous = previousTag(tag, published);
    const notes = changes(previous ? `${previous}..${tag}` : tag);
    if (!notes.length) notes.push({ ru: `Версия приложения обновлена до ${tag}.`, en: `Updated the app to ${tag}.` });
    const translated = await bilingual(notes, process.env.SVODKA_NOTES_MODEL);
    fs.writeFileSync(process.argv[3], render({ repository, tag, previous, notes: translated, signed: OPENSPEEK_SIGN_OS === 'true' }));
}

if (require.main === module) main().catch(error => { console.error(error.message); process.exitCode = 1; });

module.exports = { previousTag, changes, bilingual, render };
