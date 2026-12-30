const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync('public/static/native.js', 'utf8');
const fn = source.slice(source.indexOf('async function findStereoPcmData'), source.indexOf('async function refreshAudioDeviceLists'));
const detectSignals = vm.runInNewContext(`${fn}\nnativeRecordingSignals`);
const detect = samples => detectSignals(new Blob([samples]));

test('dictation polls the recorded audio job and copies only its own transcript', async () => {
  const app = fs.readFileSync('public/static/app.js', 'utf8');
  const status = {};
  const requests = [];
  const commands = [];
  const pendingAudioJob = { id: 'meeting-job' };
  const signal = new AbortController().signal;
  const responses = [
    new Response(JSON.stringify({ job_id: 'dictation-job' }), { status: 202 }),
    new Response(JSON.stringify({ status: 'processing' }), { status: 202 }),
    Response.json({ status: 'success', transcription: ' Пробная диктовка ' }),
  ];
  const context = {
    API_BASE_URL: '', AUDIO_JOB_ENDPOINT: '/api/analyze_audio/jobs',
    document: { getElementById: id => id === 'callRecordBtn' ? { disabled: false } : status, addEventListener() {} },
    window: { async __openSpeekInvoke(name, options) {
      commands.push([name, options]);
      if (name === 'stop_recording') return { recording_id: 'dictation-recording' };
    } },
    FormData, DEFAULT_CALL_PARTICIPANTS: 2, callRecordingPendingRead: false, pendingAudioJob,
    selectedMicrophone: () => null,
    requestTimeoutSignal: () => signal,
    setTimeout: resolve => resolve(),
    async fetch(url, options) {
      assert.equal(options.signal, signal);
      requests.push([url, options]);
      return responses.shift();
    },
  };
  const jobFunctions = app.slice(app.indexOf('async function submitAudioJob'), app.indexOf('function currentTranscriptExportSource'));
  vm.runInNewContext(`${jobFunctions}\n${source}`, context);
  await context.toggleNativeDictation();
  await context.toggleNativeDictation();

  assert.deepEqual(requests.map(([url, options]) => [url, options.method || 'GET']), [
    ['/api/recording/dictation-recording/jobs', 'POST'],
    ['/api/analyze_audio/jobs/dictation-job', 'GET'],
    ['/api/analyze_audio/jobs/dictation-job', 'GET'],
  ]);
  assert.deepEqual(JSON.parse(requests[0][1].body), {
    transcription_mode: 'local', source_kind: 'dictation', transcribe_only: 'true', cleanup_transcript:'false',
  });
  assert.deepEqual(commands.map(([name]) => name), [
    'prepare_dictation_paste', 'start_recording', 'stop_recording', 'complete_dictation', 'discard_recording',
  ]);
  assert.equal(commands[3][1].text, 'Пробная диктовка');
  assert.equal(commands[4][1].recordingId, 'dictation-recording');
  assert.equal(context.pendingAudioJob, pendingAudioJob);
});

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

test('finds the audio data after an odd-sized metadata chunk', async () => {
  const plain = wave(0, 1000);
  const extra = Buffer.from([0x4c, 0x49, 0x53, 0x54, 3, 0, 0, 0, 97, 98, 99, 0]);
  const padded = Buffer.concat([plain.subarray(0, 36), extra, plain.subarray(36)]);
  padded.writeUInt32LE(padded.length - 8, 4);
  const signal = await detect(padded);
  assert.equal(signal.mic, false);
  assert.equal(signal.system, true);
  assert.ok(signal.waveform.every(level => level > 0));
});

function callRecordingContext(samples, participantCount = 2) {
  const elements = Object.fromEntries(['callRecordBtn', 'nativeDictationStatus', 'recordingStatus', 'audioPlayback']
    .map(id => [id, { disabled: false, value: 'default', textContent: '', style: {} }]));
  const commands = [];
  const playback = [];
  const context = {
    document: { getElementById: id => elements[id] },
    window: { __openSpeekInvoke: async (name, args) => {
      commands.push([name, args?.mode]);
      if (name === 'start_recording') return { system_capture: true };
    } },
    fetchRecordedAudio: async () => new Blob([samples], { type: 'audio/wav' }),
    showSystemAudioState() {}, clearRecordingPlayback() {}, updatePrimaryActionState() {},
    callVoice: {
      start() {}, finish() {}, reset() {},
      review(waveform) { this.reviewing = true; playback.push(['review', Array.from(waveform)]); },
      togglePlayback() { playback.push(['play']); },
    },
    dictationBusy: false, callRecordingPendingRead: false, callRecordingActive: false, dictationRecording: false,
    MIN_RECORDING_BYTES: 2048,
    loadRecoveryDrafts() {},
    nativeRecordingSignals: detectSignals, Blob, URL: { createObjectURL: () => 'blob:recording' },
    selectedMicrophone: () => null,
    getCallParticipantCount: () => participantCount,
  };
  const adapter = source.slice(source.indexOf('async function toggleCallRecording'), source.indexOf('async function toggleNativeDictation'));
  vm.runInNewContext(adapter, context);
  return { context, elements, commands, playback };
}

test('a microphone-only call can be reviewed and played from the same control', async () => {
  const { context, elements, commands, playback } = callRecordingContext(wave(1000, 0));
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.deepEqual(commands.map(([name]) => name), ['start_recording', 'stop_recording', 'archive_recording']);
  assert.equal(commands[0][1], 'meeting');
  assert.deepEqual(playback.map(([mode]) => mode), ['review', 'play']);
  assert.equal(playback[0][1].length, 256);
  assert.ok(playback[0][1].every(level => level > 0));
  assert.equal(context.recordedSpeakerLayout, 'mixed');
  assert.equal(elements.audioPlayback.src, 'blob:recording');
  assert.match(elements.recordingStatus.textContent, /Системный звук не подтверждён/);
});

test('call keeps stereo while waiting for the user to start processing', async () => {
  const { context, playback } = callRecordingContext(wave(1000, 1000));
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.equal(playback[0][0], 'review');
  assert.equal(context.recordedSpeakerLayout, 'rm_left_employee_right');
});

test('a group call keeps its microphone channel when system audio is silent', async () => {
  const { context, elements, playback } = callRecordingContext(wave(1000, 0), 3);
  const invoke = context.window.__openSpeekInvoke;
  context.window.__openSpeekInvoke = async (name, args) => {
    if (name === 'start_recording') context.getCallParticipantCount = () => 2;
    return invoke(name, args);
  };
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.equal(playback[0][0], 'review');
  assert.equal(context.recordedSpeakerLayout, 'rm_left_employee_right');
  assert.equal(context.recordedParticipantCount, 3);
  assert.match(elements.recordingStatus.textContent, /Системный звук не подтверждён/);
});

test('retries fetching a finished recording without starting or stopping another call', async () => {
  const samples = wave(1000, 0);
  const { context, elements, commands, playback } = callRecordingContext(samples);
  context.fetchRecordedAudio = async () => { throw new Error('transfer failed'); };
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.match(elements.recordingStatus.textContent, /transfer failed/);
  context.fetchRecordedAudio = async () => new Blob([samples]);
  await context.toggleCallRecording();
  assert.deepEqual(commands.map(([name]) => name), ['start_recording', 'stop_recording', 'archive_recording']);
  assert.equal(playback[0][0], 'review');
});

test('keeps the stop control when a rejected stop leaves the native recording active', async () => {
  const { context, elements, commands, playback } = callRecordingContext(wave(1000, 1000));
  const invoke = context.window.__openSpeekInvoke;
  let rejectStop = true;
  context.window.__openSpeekInvoke = async (name, args) => {
    if (name === 'stop_recording' && rejectStop) {
      rejectStop = false;
      throw new Error('stop interrupted');
    }
    return invoke(name, args);
  };
  await context.toggleCallRecording();
  await context.toggleCallRecording();
  assert.equal(context.callRecordingActive, true);
  assert.equal(elements.callRecordBtn.disabled, false);
  assert.match(elements.recordingStatus.textContent, /stop interrupted/);
  await context.toggleCallRecording();
  assert.deepEqual(commands.map(([name]) => name), [
    'start_recording', 'call_recording_status', 'stop_recording', 'archive_recording',
  ]);
  assert.equal(playback[0][0], 'review');
});

test('native start captures the selected count before any stop, and uses the persisted channel layout', async () => {
  const { context } = callRecordingContext(wave(1000, 1000), 2);
  const old = context.window.__openSpeekInvoke;
  const args = [];
  context.window.__openSpeekInvoke = async (name, data) => {
    if (name === 'start_recording') {
      args.push(data);
      return old(name, data);
    }
    if (name === 'stop_recording') {
      return { recording_id:'synthetic', capture_channels:2, system_audio_present:false };
    }
    return old(name, data);
  };
  await context.toggleCallRecording();
  assert.equal(args[0].participantCount, 2);
  assert.equal(args[0].speakerLayout, undefined);
  await context.toggleCallRecording();
  assert.equal(context.recordedSpeakerLayout, 'mixed');
});

test('split recording archives each part and explains where the other parts are',async()=>{
 const {context,elements}=callRecordingContext(wave(1000,1000));
 const original=context.window.__openSpeekInvoke;
 const archived=[];
 context.window.__openSpeekInvoke=async(name,args)=>{
   if(name==='stop_recording')return {recording_id:'first',part_count:2,part_ids:['first','second']};
   if(name==='archive_recording'){archived.push(args.recordingId);return;}
   return original(name,args);
 };
 await context.toggleCallRecording(); await context.toggleCallRecording();
 assert.deepEqual(archived,['first','second']);
 assert.match(elements.recordingStatus.textContent,/2 частях.*черновик/i);
});

test('review follows both channels, preserves pauses and gives a steady tone a steady envelope', async () => {
  const steady = await detect(wave(4000, 0));
  assert.equal(steady.duration, 1);
  assert.equal(steady.waveform.length, 256);
  assert.ok(steady.waveform.every(value => value === steady.waveform[0] && value > 0));
  const audio = wave(0, 0);
  for (let frame = 0; frame < 48000; frame++) {
    if (frame < 12000) audio.writeInt16LE(3000, 44 + frame * 4);
    if (frame >= 36000) audio.writeInt16LE(9000, 46 + frame * 4);
  }
  const { waveform, mic, system } = await detect(audio);
  assert.ok(mic && system);
  assert.ok(waveform.slice(64, 192).every(level => !level));
  assert.ok(Math.abs(waveform[255] / waveform[0] - 3) < 0.00001);
  assert.deepEqual(Array.from((await detect(audio.subarray(0, 44))).waveform), []);
});
