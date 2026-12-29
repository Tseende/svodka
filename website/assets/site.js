(() => {
  const root=document.documentElement, media=matchMedia('(prefers-color-scheme:dark)'), button=document.querySelector('.theme');
  const current=()=>root.dataset.theme || (media.matches?'dark':'light');
  function reflect(){
    const t=current();button.setAttribute('aria-pressed',String(t==='dark'));
    document.querySelectorAll('[data-shot]').forEach(img=>{
      const url=document.body.dataset.assets+img.dataset.shot+'-'+t+'.webp';
      img.parentElement.querySelector('source').srcset=url;
      img.src=url; img.closest('a').href=url;
    });
  }
  button.hidden=false;
  button.addEventListener('click',()=>{root.dataset.theme=current()==='dark'?'light':'dark';try{localStorage.setItem('svodka-landing-theme',root.dataset.theme)}catch{} reflect()});
  media.addEventListener('change',reflect);reflect();
  const tabs=Array.from(document.querySelectorAll('[data-scene]'));
  function choose(key){for(const tab of tabs){const on=key===tab.dataset.scene; tab.setAttribute('aria-pressed',String(on));document.getElementById(tab.getAttribute('aria-controls')).hidden=!on;}}
  for(const tab of tabs)tab.addEventListener('click',()=>choose(tab.dataset.scene));
  choose('search');document.querySelector('.scene-tabs').hidden=false;
  document.querySelector('.lang').addEventListener('click',e=>{ e.currentTarget.hash=location.hash; });
})();
