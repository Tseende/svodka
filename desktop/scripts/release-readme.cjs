const fs = require('node:fs');
const path = require('node:path');
const { installers } = require('./release-assets.cjs');
const { minimumSystemVersion } = require('../src-tauri/tauri.bundle.conf.json').bundle.macOS;

function replaceSection(text, section, content) {
    const start = `<!-- svodka:${section} -->`;
    const end = `<!-- /svodka:${section} -->`;
    if (text.split(start).length !== 2 || text.split(end).length !== 2 || text.indexOf(start) >= text.indexOf(end)) {
        throw new Error(`Expected one README section for ${section}.`);
    }
    return text.slice(0, text.indexOf(start) + start.length) + content + text.slice(text.indexOf(end));
}

function syncReadmes(root, repository, release) {
    const { tag_name: tag, body, assets } = release;
    if (release.draft !== false || release.prerelease !== false || !release.published_at) {
        throw new Error('Expected a published stable release.');
    }
    const files = installers(repository, tag).map(file => {
        const asset = assets.find(a => a.name === file.name);
        if (!asset || asset.state !== 'uploaded' || asset.browser_download_url !== file.url ||
            !Number.isSafeInteger(asset.size) || asset.size <= 0) {
            throw new Error(`Missing or invalid installer: ${file.name}`);
        }
        return { ...file, mb: Math.max(1, Math.round(asset.size / 1_000_000)) };
    });
    const sizes = files.map(file => file.mb);
    const min = Math.min(...sizes);
    const max = Math.max(...sizes);
    // Use the build's settings even when a repository variable has since changed.
    const build = body?.match(/<!-- svodka:installers signed=(true|false) macos=(\d+(?:\.\d+){1,2}) -->/);
    const unsigned = build ? build[1] === 'false' : body?.includes('Подпись ОС для этой сборки не настроена.');
    const macOS = build?.[2] || minimumSystemVersion;
    const releases = `https://github.com/${repository}/releases`;
    const updates = new Map();
    for (const { button, mb } of files) {
        const svg = path.join(root, `docs/images/download-${button}.svg`);
        const text = fs.readFileSync(svg, 'utf8');
        if (text.match(/\d+ MB/g)?.length !== 2) throw new Error(`Unexpected size labels in ${svg}.`);
        updates.set(svg, text.replace(/\d+ MB/g, `${mb} MB`));
    }
    for (const lang of ['ru', 'en']) {
        const ru = lang === 'ru';
        const filename = path.join(root, ru ? 'README.md' : 'README.en.md');
        const buttons = files.map(({ url, button, label, installer, mb }) => {
            const format = installer.slice(1).toUpperCase();
            const alt = ru ? `Скачать Svodka ${tag} для ${label}, ${format}, ${mb} МБ` :
                `Download Svodka ${tag} for ${label}, ${format}, ${mb} MB`;
            return `  <a href="${url}"><img src="docs/images/download-${button}.svg" alt="${alt}"></a>`;
        });
        const title = ru ? `Установщики ${tag}${unsigned ? ' без подписи' : ''}` :
            `${unsigned ? 'Unsigned ' : ''}${tag} installers`;
        const block = `
<p align="center">
${buttons.join('\n')}
  <br>
  <sub><a href="${releases}/tag/${tag}">${title}</a> · macOS ${macOS}+ · <a href="${releases}">${ru ? 'Релизы' : 'Releases'}</a></sub>
</p>
`;
        const summary = ru ? `${tag} занимают ${min}–${max} МБ` : `${tag} installers range from ${min} to ${max} MB`;
        const text = replaceSection(fs.readFileSync(filename, 'utf8'), 'downloads', block);
        updates.set(filename, replaceSection(text, 'sizes', summary));
    }
    // Only write after validating all three downloads and both README templates.
    for (const [file, text] of updates) fs.writeFileSync(file, text);
}

if (require.main === module) {
    syncReadmes(process.cwd(), process.env.GITHUB_REPOSITORY, JSON.parse(fs.readFileSync(process.argv[2], 'utf8')));
}
module.exports = { syncReadmes };
