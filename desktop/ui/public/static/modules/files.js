// ===== files — функции 1008–1103, 1103–1125, 1249 (строки исходника) =====
function handleFileSelect(event) {
    const file = event.target.files[0];
    event.target.value = '';
    if (!file) return;
    hideError();
    showSelectedFile(file);
}

function showSelectedFile(file) {
    selectedUploadFile = file;
    if (file) {
        fileInfo.textContent = `Выбран: ${file.name} (${formatBytes(file.size)})`;
        setInputMode('upload');
    } else {
        fileInfo.textContent = 'Файл не выбран';
        updatePrimaryActionState();
    }
}

function initFileDropZone() {
    const dropZone = document.getElementById('fileDropZone');
    if (!dropZone) {
        return;
    }

    const setDragState = (active) => {
        dropZone.classList.toggle('is-dragover', active);
    };

    const hasFiles = (event) => Array.from(event.dataTransfer?.types || []).includes('Files');

    dropZone.addEventListener('dragover', (event) => {
        if (!hasFiles(event)) {
            return;
        }
        event.preventDefault();
        event.dataTransfer.dropEffect = 'copy';
        setDragState(true);
    });

    dropZone.addEventListener('dragleave', (event) => {
        if (!dropZone.contains(event.relatedTarget)) {
            setDragState(false);
        }
    });

    dropZone.addEventListener('drop', (event) => {
        if (!hasFiles(event)) {
            return;
        }
        event.preventDefault();
        setDragState(false);

        const file = event.dataTransfer.files[0];
        if (!file) {
            return;
        }

        const dot = file.name.lastIndexOf('.');
        const extension = dot > 0 ? file.name.slice(dot).toLowerCase() : '';
        if (!DROPPABLE_EXTENSIONS.includes(extension)) {
            showError(`Формат ${extension || 'файла'} не поддерживается. Допустимы: ${DROPPABLE_EXTENSIONS.join(', ')}`);
            return;
        }

        hideError();
        showSelectedFile(file);
    });
}

function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) {
        return '0 B';
    }

    const units = ['B', 'KB', 'MB', 'GB'];
    let value = bytes;
    let unitIndex = 0;

    while (value >= 1024 && unitIndex < units.length - 1) {
        value /= 1024;
        unitIndex += 1;
    }

    return `${value.toFixed(unitIndex === 0 ? 0 : 2)} ${units[unitIndex]}`;
}
