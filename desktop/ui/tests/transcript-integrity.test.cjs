const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const source = name => fs.readFileSync(`public/static/${name}.js`, 'utf8');
function functions(file, ...names) {
  const script = source(file);
  return names.map(name => {
    const start = script.search(new RegExp(`^(async )?function ${name}[(]`, 'm'));
    assert.notEqual(start, -1, name);
    return script.slice(start, script.indexOf('\n}', start) + 2);
  }).join('\n');
}

const noop = () => {};
function workspace(overrides = {}) {
  const context = {
    FormData, Blob, API_BASE_URL: '', requestTimeoutSignal: noop,
    canSwitchTranscript: () => true, transcriptInProgress: () => false,
    historyDetailToken: 0, currentAnalysisId: 1, analysisType: { options: [] },
    lengthMode: { value: 'Medium' }, chatInput: { value: 'Первая встреча', style: {} },
    resultsSection: { scrollIntoView: noop }, HistoryUtils: {
      typeLabel: noop, lengthLabel: noop, formatDateTime: noop,
    },
    document: { createElement: () => ({}), getElementById: () => null },
    analysisWarnings: { style: {}, appendChild(node) { this.warning = node.textContent; } },
    resetVariants: noop, renderAnalysisMetadata: noop, updateResultTitle: noop,
    feedShowReport: noop, showResults: noop, setVariantActionsEnabled: noop,
    syncRecentSelection: noop, loadChatHistory: noop, updateChatVisibility: noop,
    ...overrides,
  };
  vm.runInNewContext([
    functions('modules/chat', 'clearChatDraft'),
    functions('modules/results', 'loadAnalysisDetail', 'saveAnalysis'),
    functions('app', 'isMetadataFlagSet', 'renderAnalysisWarnings', 'clearAll', 'analyzeAudio'),
  ].join('\n'), context);
  return context;
}

test('reselecting a meeting keeps its draft, switching meetings clears it', async () => {
  const ctx = workspace({ fetch: async () => Response.json({
    status: 'success', analysis: { analysis_result: 'Вторая встреча' },
  }) });
  await ctx.loadAnalysisDetail(1);
  assert.equal(ctx.chatInput.value, 'Первая встреча');
  await ctx.loadAnalysisDetail(2);
  assert.equal(ctx.currentAnalysisId, 2);
  assert.equal(ctx.chatInput.value, '');
});

test('partial transcription flag reaches storage and warns on reopen', async () => {
  let partial;
  const ctx = workspace({ fetch: async (url, options) => {
    if (options) {
      partial = options.body.get('transcription_partial');
      return Response.json({ id: 2 });
    }
    return Response.json({ status: 'success', analysis: {
      analysis_result: 'Итоги', transcription_partial: Number(partial === 'true'),
    } });
  } });
  await ctx.saveAnalysis({ transcription: 'Часть', metadata: { transcription_partial: true } });
  assert.equal(partial, 'true');
  await ctx.loadAnalysisDetail(2);
  assert.match(ctx.analysisWarnings.warning, /Часть аудио/);
  ctx.renderAnalysisWarnings([], { transcription_partial: 0 });
  assert.equal(ctx.analysisWarnings.style.display, 'none');
});

test('reset clears the folder destination even with an empty template picker', () => {
  let destination = '12';
  const nodes = { resultText: { checked: false }, transcriptEdition: { value: 'corrected' } };
  const ctx = workspace({
    document: { getElementById: id => nodes[id] },
    meetingLibrary: {setDestination: id => { destination = id; }},
    audioInput: {}, textInput: { value: 'текст' }, fileInfo: {}, recordedBlob: {},
    syncCustomSelect: noop, hideResults: noop, hideError: noop, callRecordingId: null,
    resetCallParticipantCount: noop, updateServiceStatus: noop, callVoice: { reset: noop },
    setInputMode: noop, DEFAULT_INPUT_MODE: 'upload',
  });
  ctx.clearAll();
  assert.equal(destination, '');
  assert.equal(nodes.resultText.checked, true);
  assert.equal(nodes.transcriptEdition.value, 'raw');
  assert.equal(ctx.analysisType.value, '');
  assert.equal(ctx.recordedBlob, null);
  assert.equal(ctx.currentAnalysisId, null);
  assert.equal(ctx.chatInput.value, '');
});

test('local transcript-only requests and notice use the same explicit cleanup preference', async () => {
  const nodes = {
    resumeAudioJobBtn: {}, analysisActions: {}, quickSettings: {}, resultChoice: {}, resultReport: { checked: false },
    transcriptEdition: { value: 'raw' }, templateGroup: {}, editionGroup: {}, analyzeLabel: {},
    analyzeIcon: { setAttribute: noop }, processingRoute: {}, meetingRoute: {},
  };
  const ctx = workspace({
    document: { getElementById: id => nodes[id] }, transcriptionModeSelect: { value: 'local' },
    CLOUD_TRANSCRIPTION_MODE: 'cloud', CALL_CLEANUP_STORAGE_KEY: 'cleanup',
    currentInputMode: 'upload', selectedUploadFile: new Blob(['audio']), isTextFile: () => false,
    analyzeBtn: {}, clearBtn: {}, callParticipants: {}, syncCustomSelect: noop,
    callRecordingActive: false, callRecordingPendingRead: false, analysisInProgress: false,
    recordedBlob: null, pendingAudioJob: null, MIN_RECORDING_BYTES: 1,
    confirmTextDestination: async () => ({provider:'test',model:'test',revision:'test'}),
    feedProgressStep: noop, submitAudioJob: form => form.get('cleanup_transcript'),
  });
  vm.runInNewContext(source('modules/prefs'), ctx);
  for (const setting of [null, 'false', 'true']) {
    ctx.localStorage = { getItem: key => key === 'cleanup' ? setting : null };
    ctx.updatePrimaryActionState();
    assert.equal(nodes.editionGroup.hidden, setting !== 'true');
    assert.doesNotMatch(nodes.processingRoute.textContent, /Правка|Итоги/);
    assert.equal(ctx.currentResultChoice().cleanup, false);
    nodes.transcriptEdition.value = 'corrected';
    ctx.updatePrimaryActionState();
    const { cleanup, transcribeOnly } = ctx.currentResultChoice();
    assert.equal(nodes.processingRoute.textContent.includes('Правка'), setting === 'true');
    assert.equal(await ctx.analyzeAudio(transcribeOnly, { file: ctx.selectedUploadFile, cleanup }), String(setting === 'true'));
  }
  ctx.localStorage.getItem = () => 'false';
  ctx.updatePrimaryActionState();
  assert.equal(nodes.transcriptEdition.value, 'raw');
  assert.equal(nodes.editionGroup.hidden, true);
});

test('an untimed hit restores full text after a timed search', async () => {
  const text = {
    dataset: { timed: 'true' }, classList: { contains: () => false },
    closest: () => ({ querySelector: selector => {
      assert.equal(selector, '.transcription-view-toggle');
      return { click() { delete text.dataset.timed; } };
    } }),
  };
  const ctx = workspace({
    transcriptNavigationToken: 0, resultTab: () => ({}), selectResultView: noop, currentTranscription: 'Первый пропуск второй',
    feedEl: {dataset: {view:'transcript'}},
    feedVariantEls: { transcription: { isConnected: true, querySelector: () => text } },
    requestAnimationFrame: noop,
  });
  vm.runInNewContext(functions('modules/results', 'openTranscriptHit'), ctx);
  await ctx.openTranscriptHit({ analysis_id: 1, segment_idx: null });
  assert.equal(text.dataset.timed, undefined);
});

test('source links use one segment load and abandon navigation after a view change', async () => {
  let ready, requests = 0;
  const turn = {};
  const text = {
    dataset: {}, classList: {contains: () => false},
    querySelector: selector => selector === '[data-segment-index="1"]' ? turn : null,
  };
  const message = {
    isConnected: true, querySelector: () => text,
    reviewReady: new Promise(resolve => {ready = resolve;}),
  };
  const ctx = workspace({
    transcriptNavigationToken: 0, currentTranscription: 'Первая и вторая реплики',
    resultTab: () => ({}), selectResultView: noop, requestAnimationFrame: noop,
    feedEl: {dataset:{view:'transcript'}}, feedVariantEls:{transcription:message},
    fetch: () => { requests++; throw new Error('duplicate segment request'); },
  });
  vm.runInNewContext(functions('modules/results', 'openTranscriptHit'), ctx);
  const hit = {analysis_id:1, segment_idx:1};
  const pending = ctx.openTranscriptHit(hit);
  await Promise.resolve();
  ctx.feedEl.dataset.view = 'report';
  text.dataset.timed = 'true';
  ready();
  assert.equal(await pending, undefined);
  ctx.feedEl.dataset.view = 'transcript';
  assert.equal(await ctx.openTranscriptHit(hit),turn);
  assert.equal(requests,0);
});

test('incomplete capture is warned on history reopen separately from recognition quality', async () => {
  const ctx = workspace({ fetch: async () => Response.json({
    status:'success', analysis:{analysis_result:'Готовые итоги', capture_partial:1, transcription_partial:0},
  }) });
  await ctx.loadAnalysisDetail(2);
  assert.match(ctx.analysisWarnings.warning, /завершилась досрочно/);
  ctx.renderAnalysisWarnings([], { capture_partial:null, transcription_partial:0 });
  assert.equal(ctx.analysisWarnings.style.display, 'none');
  ctx.renderAnalysisWarnings([], { capture_partial:0, transcription_partial:1 });
  assert.match(ctx.analysisWarnings.warning, /не удалось расшифровать/);
});

test('saving text reports records the returned route as metadata, never as new consent',async()=>{
  let body;
  const ctx=workspace({fetch:async(url,options)=>{
    assert.equal(url,'/api/save_analysis'); body=options.body;
    return Response.json({id:9});
  }});
  const route={provider:'test',model:'returned',endpoint:'https://test.invalid',upstream:null};
  await ctx.saveAnalysis({analysis:'Тестовый отчёт',source_text:'Тестовый исходный текст',metadata:{text_route:route}});
  assert.deepEqual(JSON.parse(body.get('text_route')),route);
  assert.equal(body.has('confirmed_text_route'),false);
});
