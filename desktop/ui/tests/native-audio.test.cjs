const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync('public/static/native.js', 'utf8');
const fn = source.slice(source.indexOf('async function nativeRecordingSignals'), source.indexOf('async function refreshAudioDeviceLists'));
const detectSignals = vm.runInNewContext(`${fn}\nnativeRecordingSignals`);
const detect = samples => detectSignals(new Blob([samples]));
function wave(left, right) {
  const frames = 48000;
  const data = Buffer.alloc(44 + frames * 4);
  data.write('RIFF', 0); data.writeUInt32LE(data.length - 8, 4); data.write('WAVEfmt ', 8);
  data.writeUInt32LE(16, 16); data.writeUInt16LE(1, 20); data.writeUInt16LE(2, 22);
  data.writeUInt32LE(48000, 24); data.writeUInt32LE(192000, 28); data.writeUInt16LE(4, 32); data.writeUInt16LE(16, 34);
  data.write('data', 36); data.writeUInt32LE(frames * 4, 40);
  for (let i = 0; i < frames; i++) { data.writeInt16LE(left, 44 + i * 4); data.writeInt16LE(right, 46 + i * 4); }
  return data;
}
test('detects signal in each WAV channel independently', async () => {
  assert.equal((await detect(wave(1000, 1000))).system, true);
  assert.equal((await detect(wave(1000, 0))).system, false);
  assert.equal((await detect(wave(0, 1000))).mic, false);
  assert.equal(await detect(Buffer.alloc(10)), null);
});

function callRecordingContext(samples, mode, consent = false, participantCount = 2) {
  const elements = Object.fromEntries(['callRecordBtn', 'nativeDictationStatus', 'recordingStatus', 'audioPlayback']
    .map(id => [id, { disabled: false, value: 'default', textContent: '', style: {} }]));
  const commands = [];
  const analyses = [];
  const context = {
    document: { getElementById: id => elements[id] },
    window: { __openSpeekInvoke: async (name, args) => {
      commands.push([name, args?.mode]);
      if (name === 'start_recording') return { system_capture: true };
    } },
    fetchRecordedAudio: async () => new Blob([samples], { type: 'audio/wav' }),
    showSystemAudioState() {}, clearRecordingPlayback() {}, setCallRecordButton() {}, updatePrimaryActionState() {},
    dictationBusy: false, callRecordingPendingRead: false, callRecordingActive: false, dictationRecording: false,
    analysisInProgress: false, MIN_RECORDING_BYTES: 2048,
    transcriptionModeSelect: { value: mode }, LOCAL_TRANSCRIPTION_MODE: 'local',
    nativeRecordingSignals: detectSignals, Blob, URL: { createObjectURL: () => 'blob:recording' },
    hasCloudTranscriptionConsent: () => consent,
    selectedMicrophone: () => null,
    loadCallParticipantCount: () => participantCount,
    startAnalysis: (transcribeOnly, sourceMode) => analyses.push([transcribeOnly, sourceMode]),
  };
  const adapter = source.slice(source.indexOf('async function toggleCallRecording'), source.indexOf('async function toggleNativeDictation'));
  vm.runInNewContext(adapter, context);
  return { context, elements, commands, analyses };
}

test('local call opens the recording transcript even when only the microphone has signal', async () => {
  const { context, elements, commands, analyses } = callRecordingContext(wave(1000, 0), 'local');
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.deepEqual(commands.map(([name]) => name), ['start_recording', 'stop_recording', 'archive_recording']);
  assert.equal(commands[0][1], 'meeting');
  assert.deepEqual(analyses, [[true, 'record']]);
  assert.equal(context.recordedSpeakerLayout, 'mixed');
  assert.equal(elements.audioPlayback.src, 'blob:recording');
  assert.match(elements.recordingStatus.textContent, /Системный звук не подтверждён/);
});

test('call waits for manual cloud consent and keeps stereo for later analysis', async () => {
  const { context, elements, analyses } = callRecordingContext(wave(1000, 1000), 'cloud');
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.deepEqual(analyses, []);
  assert.equal(context.recordedSpeakerLayout, 'rm_left_employee_right');
  assert.match(elements.recordingStatus.textContent, /запустите анализ вручную/);
});

test('a group call keeps its microphone channel when system audio is silent', async () => {
  const { context, elements, analyses } = callRecordingContext(wave(1000, 0), 'local', false, 3);
  await context.toggleCallRecording();
  context.loadCallParticipantCount = () => 2;
  await context.toggleCallRecording();
  assert.deepEqual(analyses, [[true, 'record']]);
  assert.equal(context.recordedSpeakerLayout, 'rm_left_employee_right');
  assert.equal(context.recordedParticipantCount, 3);
  assert.match(elements.recordingStatus.textContent, /Системный звук не подтверждён/);
});

test('retries fetching a finished recording without starting or stopping another call', async () => {
  const samples = wave(1000, 0);
  const { context, elements, commands, analyses } = callRecordingContext(samples, 'local');
  context.fetchRecordedAudio = async () => { throw new Error('transfer failed'); };
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.match(elements.recordingStatus.textContent, /transfer failed/);
  context.fetchRecordedAudio = async () => new Blob([samples]);
  await context.toggleCallRecording();
  assert.deepEqual(commands.map(([name]) => name), ['start_recording', 'stop_recording', 'archive_recording']);
  assert.deepEqual(analyses, [[true, 'record']]);
});
