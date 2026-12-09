// Release-only entry point: validate inputs before preparing or building anything.
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const root = path.resolve(__dirname, '..');
const env = process.env;
const required = (names) => names.every((name) => env[name]?.trim());
const fail = (message) => { console.error(message); process.exit(1); };
let bundles;
let signingConfig = {};
if (process.platform === 'darwin') {
  if (!env.APPLE_SIGNING_IDENTITY?.trim().startsWith('Developer ID Application:')) {
    fail('A Developer ID Application identity is required in APPLE_SIGNING_IDENTITY.');
  }
  if (!required(['APPLE_ID', 'APPLE_PASSWORD', 'APPLE_TEAM_ID']) &&
      !required(['APPLE_API_ISSUER', 'APPLE_API_KEY', 'APPLE_API_KEY_PATH'])) {
    fail('Set a complete Apple ID or App Store Connect API credential set for notarization.');
  }
  bundles = 'dmg';
} else if (process.platform === 'win32') {
  if (!required(['WINDOWS_CERTIFICATE_THUMBPRINT', 'WINDOWS_TIMESTAMP_URL'])) {
    fail('Set WINDOWS_CERTIFICATE_THUMBPRINT and WINDOWS_TIMESTAMP_URL for signing.');
  }
  const thumbprint = env.WINDOWS_CERTIFICATE_THUMBPRINT.replace(/\s/g, '');
  if (!/^[a-f\d]{40}$/i.test(thumbprint)) fail('Invalid certificate thumbprint.');
  let timestamp;
  try { timestamp = new URL(env.WINDOWS_TIMESTAMP_URL); } catch { fail('Invalid timestamp URL.'); }
  if (!['http:', 'https:'].includes(timestamp.protocol)) fail('Invalid timestamp URL protocol.');
  signingConfig = { bundle: { windows: { certificateThumbprint: thumbprint, digestAlgorithm: 'sha256', timestampUrl: timestamp.href, tsp: true } } };
  bundles = 'nsis';
} else {
  fail('Signed release builds must run on macOS or Windows.');
}
function run(args) {
  const result = spawnSync(process.execPath, args, { cwd: root, env, stdio: 'inherit' });
  if (result.error) fail(result.error.message);
  if (result.status !== 0) process.exit(result.status || 1);
}
let config = 'src-tauri/tauri.bundle.conf.json';
let prepared = false;
const args = process.argv.slice(2);
while (args.length) {
  const option = args.shift();
  if (option === '--prepared') prepared = true;
  else if (option === '--config' && args[0]) config = args.shift();
  else if (option === '--bundles' && args[0]) bundles = args.shift();
  else fail(`Unsupported build argument: ${option}`);
}
if (!prepared) run([path.join(root, 'scripts', 'prepare-runtime.cjs')]);
run([require.resolve('@tauri-apps/cli/tauri.js'), 'build', '--config', config, '--config', JSON.stringify(signingConfig), '--bundles', bundles]);
