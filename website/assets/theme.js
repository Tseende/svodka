try { const t=localStorage.getItem('svodka-landing-theme'); if(t==='dark'||t==='light')document.documentElement.dataset.theme=t; } catch {}
