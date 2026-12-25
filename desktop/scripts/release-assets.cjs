const platforms = {
    'windows-x86_64': { installer: '.exe', update: '.exe', label: 'Windows x64', button: 'windows' },
    'darwin-aarch64': { installer: '.dmg', update: '.app.tar.gz', label: 'Mac Apple Silicon', button: 'apple-silicon' },
    'darwin-x86_64': { installer: '.dmg', update: '.app.tar.gz', label: 'Mac Intel', button: 'intel' },
};

const stableTag = /^v\d+\.\d+\.\d+$/;

const assetStem = (version, platform) => `svodka-${version}-${platform}`;

function installers(repository, tag) {
    if (!/^[\w.-]+\/[\w.-]+$/.test(repository) || !stableTag.test(tag)) {
        throw new Error('Expected owner/repo and a stable vX.Y.Z tag.');
    }
    return Object.entries(platforms).map(([platform, { installer, label, button }]) => {
        const name = assetStem(tag.slice(1), platform) + installer;
        const url = `https://github.com/${repository}/releases/download/${tag}/${name}`;
        return { name, url, label, button, installer };
    });
}

module.exports = { platforms, assetStem, stableTag, installers };
