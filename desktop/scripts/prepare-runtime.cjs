const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const ortVersion = '1.23.2';
const integrity = 'OBTsG0W8ddBVOeVVVychpVBS87A9YV5sa2hJ6lc025T97Le+J4v++PwSC4XFs1C62SWyNdof0Mh4KvnZgtt4aw==';
const platform = process.platform;
const arch = process.arch;
const library = {
    darwin: `libonnxruntime.${ortVersion}.dylib`,
    win32: 'onnxruntime.dll',
    linux: 'libonnxruntime.so.1',
}[platform];
if (!library || !['x64', 'arm64'].includes(arch)) {
    throw new Error(`OpenSpeek runtime is unavailable for ${platform}/${arch}`);
}

// Pinned NeMo-Speech.cpp release used for local speaker diarization.
// https://github.com/NVIDIA/NeMo-Speech.cpp/releases/tag/v0.3.1
const nemoVersion = '0.3.1';
const nemoAssets = {
    'darwin-arm64': ['nemo-speech-0.3.1-macos-aarch64-cpu.tar.gz', 'd829fedaf29a397c7ce2ff86761c465323efdeab1c61851e2b249cf8e8f85122'],
    'darwin-x64': ['nemo-speech-0.3.1-macos-x86_64-cpu.tar.gz', '4cbb90da580458391f768f4f3c4cb3650b0e5837972f06a84e231923577bbc1a'],
    'win32-x64': ['nemo-speech-0.3.1-windows-x86_64-cpu.zip', '18b422adc6866fcc0778c6505a5ea0bd5d4e10e4916cde6b8687b63ac25ae3c8'],
    'linux-x64': ['nemo-speech-0.3.1-linux-x86_64-cpu.tar.gz', '3613e32436ed8a760b6faafdb70121c53fe2a39341df33182fd946685d712e68'],
    'linux-arm64': ['nemo-speech-0.3.1-linux-aarch64-cpu.tar.gz', '8d419001d733b0bda8611b38be3f4db13df2efe01d7f56c9be75f140877afdb5'],
};
const nemoGpuAssets = {
    'darwin-arm64': ['nemo-speech-0.3.1-macos-aarch64-metal.tar.gz', '97f776f7dfb2c17c591105b1fab5125908ce7ac235d8d34fe0193e47595df326'],
    'win32-x64': ['nemo-speech-0.3.1-windows-x86_64-vulkan.zip', '3427c6c73003fbb68faa6ff1c0a71adabf22a1814688da6bde05ed8a144a91ea'],
};

const desktop = path.resolve(__dirname, '..');
const target = path.join(desktop, 'src-tauri', 'runtime');
const bin = path.join(target, 'bin');
const licenses = path.join(target, 'licenses');
const ffmpegName = platform === 'win32' ? 'ffmpeg.exe' : 'ffmpeg';
const ffmpegSources = [
    ['https://ffmpeg.org/releases/', 'ffmpeg-9.1.tar.xz', '1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433'],
    ['https://downloads.sourceforge.net/project/lame/lame/4.0/', 'lame-4.0.tar.gz', '3df5124d5ad3a98312ffd7ba6a9b36230e4f8a3e66d3ce0f425e336c32d216eb'],
];

async function download(url, destination, expected) {
    const response = await fetch(url, { redirect: 'follow' });
    if (!response.ok) throw new Error(`Download failed (HTTP ${response.status}): ${url}`);
    const buffer = Buffer.from(await response.arrayBuffer());
    const digest = createHash('sha256').update(buffer).digest('hex');
    if (digest !== expected) throw new Error(`Checksum mismatch: ${url}`);
    fs.writeFileSync(destination, buffer);
}

async function prepareFfmpeg() {
    const script = path.join(__dirname, 'build-ffmpeg.sh');
    const notice = path.join(__dirname, 'ffmpeg-NOTICE.md');
    const executable = path.join(bin, ffmpegName);
    const stamp = path.join(licenses, '.build-id');
    const archives = ffmpegSources.map(([, archive]) => archive);
    const buildId = createHash('sha256')
        .update(JSON.stringify([platform, arch, ffmpegSources]))
        .update(fs.readFileSync(script)).update(fs.readFileSync(notice)).digest('hex');
    if (fs.existsSync(executable) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8') === buildId
        && [...archives, 'FFmpeg-LGPL-2.1.txt', 'LAME-LGPL-2.1.txt', 'LAME-NOTICE.txt', 'NOTICE.md', 'build-ffmpeg.sh']
            .every(name => fs.existsSync(path.join(licenses, name)))) return;

    const env = { ...process.env };
    let bash = 'bash';
    if (platform === 'win32') {
        const msys = process.env.OPENSPEEK_MSYS2_ROOT || 'C:\\msys64';
        bash = path.join(msys, 'usr', 'bin', 'bash.exe');
        if (!fs.existsSync(bash) || !fs.existsSync(path.join(msys, 'ucrt64', 'bin', 'gcc.exe'))) {
            throw new Error('Install the MSYS2 UCRT64 build tools documented in desktop/README.md, or set OPENSPEEK_MSYS2_ROOT.');
        }
        env.MSYSTEM = 'UCRT64';
        env.CHERE_INVOKING = '1';
    }
    const staging = fs.mkdtempSync(path.join(os.tmpdir(), 'openspeek-ffmpeg-'));
    try {
        await Promise.all(ffmpegSources.map(([base, archive, hash]) => download(base + archive, path.join(staging, archive), hash)));
        fs.copyFileSync(script, path.join(staging, 'build-ffmpeg.sh'));
        const flags = platform === 'win32' ? ['--login'] : [];
        execFileSync(bash, [...flags, 'build-ffmpeg.sh', ...archives, String(Math.min(os.availableParallelism(), 8))], {
            cwd: staging, env, stdio: 'inherit',
        });
        const built = path.join(staging, 'ffmpeg-src', ffmpegName);
        execFileSync(built, ['-version'], { stdio: 'inherit' });
        fs.rmSync(licenses, { recursive: true, force: true });
        fs.mkdirSync(licenses, { recursive: true });
        for (const archive of archives) fs.copyFileSync(path.join(staging, archive), path.join(licenses, archive));
        fs.copyFileSync(path.join(staging, 'ffmpeg-src', 'COPYING.LGPLv2.1'), path.join(licenses, 'FFmpeg-LGPL-2.1.txt'));
        fs.copyFileSync(path.join(staging, 'lame-src', 'COPYING'), path.join(licenses, 'LAME-LGPL-2.1.txt'));
        fs.copyFileSync(path.join(staging, 'lame-src', 'LICENSE'), path.join(licenses, 'LAME-NOTICE.txt'));
        fs.copyFileSync(script, path.join(licenses, 'build-ffmpeg.sh'));
        fs.copyFileSync(notice, path.join(licenses, 'NOTICE.md'));
        fs.copyFileSync(built, executable);
        if (platform !== 'win32') fs.chmodSync(executable, 0o755);
        fs.writeFileSync(stamp, buildId);
    } finally {
        fs.rmSync(staging, { recursive: true, force: true });
    }
}

async function prepareNemo(asset, destination) {
    const [archiveName, sha256] = asset;
    const staging = fs.mkdtempSync(path.join(os.tmpdir(), 'openspeek-nemo-'));
    try {
        const archive = path.join(staging, archiveName);
        await download(
            `https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v${nemoVersion}/${archiveName}`,
            archive,
            sha256,
        );
        fs.rmSync(destination, { recursive: true, force: true });
        fs.mkdirSync(destination, { recursive: true });
        if (platform === 'win32') {
            try {
                execFileSync('tar', ['-xf', archive, '-C', staging], { stdio: 'inherit' });
            } catch {
                const quote = (value) => `'${value.replaceAll("'", "''")}'`;
                execFileSync('powershell', [
                    '-NoProfile',
                    '-Command',
                    `Expand-Archive -LiteralPath ${quote(archive)} -DestinationPath ${quote(staging)} -Force`,
                ], { stdio: 'inherit' });
            }
            const root = fs.readdirSync(staging).find((name) =>
                fs.statSync(path.join(staging, name)).isDirectory());
            if (!root) throw new Error('NeMo-Speech archive has no top-level directory.');
            fs.cpSync(path.join(staging, root), destination, { recursive: true });
        } else {
            // Extract directly so the archive's relative dylib symlinks stay valid.
            execFileSync('tar', ['-xf', archive, '-C', destination, '--strip-components=1'], { stdio: 'inherit' });
            fs.chmodSync(path.join(destination, 'bin', 'nemo-speech'), 0o755);
        }
    } finally {
        fs.rmSync(staging, { recursive: true, force: true });
    }
}

async function main() {
    fs.mkdirSync(bin, { recursive: true });
    await prepareFfmpeg();
    const staging = fs.mkdtempSync(path.join(os.tmpdir(), 'openspeek-runtime-'));
    try {
        const npm = process.env.npm_execpath;
        if (!npm) throw new Error('Run this script with npm run prepare-runtime.');
        const output = execFileSync(process.execPath, [
            npm, 'pack', `onnxruntime-node@${ortVersion}`, '--ignore-scripts', '--json', '--pack-destination', staging,
        ], { encoding: 'utf8' });
        const archive = path.join(staging, JSON.parse(output)[0].filename);
        const digest = createHash('sha512').update(fs.readFileSync(archive)).digest('base64');
        if (digest !== integrity) throw new Error('ONNX Runtime archive checksum mismatch.');
        const libraries = platform === 'win32' && arch === 'x64'
            ? [library, 'DirectML.dll', 'dxcompiler.dll', 'dxil.dll'] : [library];
        const packageBin = `package/bin/napi-v6/${platform}/${arch}`;
        execFileSync('tar', ['-xzf', archive, '-C', staging, ...libraries.map(name => `${packageBin}/${name}`)], { stdio: 'inherit' });
        for (const name of libraries) {
            fs.copyFileSync(path.join(staging, packageBin, name), path.join(bin, name));
        }
    } finally {
        fs.rmSync(staging, { recursive: true, force: true });
    }
    const key = `${platform}-${arch}`;
    const cpu = nemoAssets[key];
    if (!cpu) throw new Error(`NeMo-Speech is unavailable for ${platform}/${arch}`);
    const destination = path.join(target, 'nemo-speech');
    await prepareNemo(cpu, destination);
    const gpu = nemoGpuAssets[key];
    if (gpu) await prepareNemo(gpu, path.join(destination, 'gpu'));
}

main().catch((error) => {
    console.error(error);
    process.exit(1);
});
