// ===== files — функции 1008–1103, 1103–1125, 1249 (строки исходника) =====
function handleFileSelect(event) {
    const files = Array.from(event.target.files);
    event.target.value = '';
    importQueue.select(files);
}

function showSelectedFile(file) {
    selectedUploadFile = file;
    if (file) {
        fileInfo.textContent = `${file.name} (${formatBytes(file.size)})`;
        setInputMode('upload');
    } else {
        fileInfo.textContent = '';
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

        const files = Array.from(event.dataTransfer.files);
        if (files.length === 1 && !DROPPABLE_EXTENSIONS.some(ext => files[0].name.toLowerCase().endsWith(ext))) {
            showError('Выберите аудио, видео или текстовый файл.');
            return;
        }
        importQueue.select(files);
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
