// ===== chat — вопросы по отчёту; сообщения показываются в общей ленте (feed.js) =====
function renderChatMessages(messages) {
    (messages || []).forEach((m) => {
        if (m.role === 'user') {
            feedUser(m.content).classList.add('chat-question');
        } else {
            showChatReply({
                label: 'svodka',
                model: shortModelName(m.model_used),
                markdown: m.content,
                copyText: m.content,
            });
        }
    });
}

function updateChatVisibility() {
    const ready = Boolean(currentAnalysisId && currentAnalysis);
    if (chatInput) {
        chatInput.closest('.feed-input').hidden = !ready;
        chatInput.disabled = !ready || chatSending;
    }
    resultTab('chat').hidden = !ready;
    if (chatSendBtn) chatSendBtn.disabled = !ready || chatSending;
}

async function loadChatHistory() {
    if (!currentAnalysisId) return;
    const analysisId = currentAnalysisId;
    try {
        const res = await fetch(`${API_BASE_URL}/api/analyses/${analysisId}/chat`);
        if (!res.ok) return;
        const data = await res.json();
        if (analysisId === currentAnalysisId) renderChatMessages(data.messages || []);
    } catch (e) { console.warn('loadChatHistory failed', e); }
    updateChatVisibility();
}

async function sendChatMessage() {
    if (chatSending || !currentAnalysisId || !currentAnalysis) return;
    const text = chatInput ? chatInput.value.trim() : '';
    if (!text) return;
    const analysisId = currentAnalysisId;
    chatSending = true;
    updateChatVisibility();
    if (chatInput) {
        chatInput.value = '';
        chatInput.style.height = 'auto';
    }
    selectResultView('chat');
    const question = feedUser(text);
    question.classList.add('chat-question');
    animateChatEntrance(question, true);
    const wait = showChatThinking();
    try {
        const res = await fetch(`${API_BASE_URL}/api/analyses/${analysisId}/chat`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ message: text })
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) {
            throw new Error(data.detail || `HTTP ${res.status}`);
        }
        if (analysisId !== currentAnalysisId || !question.isConnected || !wait.isConnected) {
            wait.remove();
            return;
        }
        showChatReply({
            label: 'svodka',
            model: shortModelName(data.model_used),
            markdown: data.reply || '',
            copyText: data.reply || '',
        }, { pending: wait });
    } catch (e) {
        wait.remove();
        if (analysisId === currentAnalysisId && question.isConnected) {
            question.remove();
            if (chatInput && !chatInput.value) chatInput.value = text;
            feedNote(e.message || 'Ошибка отправки', 'error');
        }
    } finally {
        chatSending = false;
        updateChatVisibility();
        if (chatInput && !chatInput.disabled) chatInput.focus();
    }
}
