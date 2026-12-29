const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync('public/static/modules/library.js','utf8');
const settingsHTML=fs.readFileSync('app/settings.html','utf8');
test('MCP is discoverable in its own settings panel, not nested in transcription',()=>{
 assert.match(settingsHTML,/data-settings-panel="settings-integrations"/);
 assert.match(settingsHTML,/<section class="settings-panel" id="settings-integrations"/);
 assert.ok(settingsHTML.indexOf('id="enableMcp"')>settingsHTML.indexOf('id="settings-integrations"'));
});
test('client configs retain paths, escape arguments and use the correct schema',()=>{
 const fn=source.slice(source.indexOf('function mcpClientConfig'),source.indexOf('(function librarySettings'));
 const cfg=vm.runInNewContext(fn+'\nmcpClientConfig');
 const command='C:\\Example Path\\svodka.exe',args=['--mcp','C:\\db "test".sqlite'];
 const claude=JSON.parse(cfg('claude',command,args).config);
 assert.deepEqual(claude,{mcpServers:{svodka:{command,args}}});
 assert.match(cfg('codex',command,args).config,/^\[mcp_servers\.svodka\]/);
 const hermes=cfg('hermes',command,args).config;
 assert.deepEqual(JSON.parse(hermes.split('svodka: ')[1]),{command,args});
 assert.equal(cfg('codex',command,args).check,'codex mcp get svodka');
});
test('only explicit permission controls write settings; client selection and copy do not; failed writes restore saved permissions',async ()=>{
 const calls=[], copies=[], nodes={}; let fail=false;
 const tick=()=>new Promise(resolve=>setImmediate(resolve));
 class Node {
   constructor(tag=''){this.tag=tag;this.listeners={};this.children=[];this.value='';this.checked=false;this.hidden=false;this.isConnected=true;this.classList={add(){},remove(){},toggle(){}};}
   addEventListener(event,fn){this.listeners[event]=fn;}
   append(...children){this.children.push(...children);}
   replaceChildren(){this.children=[];}
   matches(s){return this.tag==='input';}
   querySelectorAll(s){return this.children.flatMap(n=>n.children).filter(n=>n.tag==='input'&&(!s.includes(':checked')||n.checked));}
 }
 const get=id=>nodes[id]??=new Node();
 const data=()=>({mcp:false,retain_audio:true,folders:[{id:12,name:'Test folder',shared:false}],command:'demo',args:['--mcp','demo.db']});
 let saved=data();
 const context={document:{getElementById:get,createElement:tag=>new Node(tag)},window:{addEventListener(){},__openSpeekInvoke:async(cmd,p)=>copies.push([cmd,p.text])},localStorage:{setItem(){}},
  initSettingsSwitch:node=>(checked)=>node.checked=checked,syncCustomSelect(){},
  libraryRequest:async(path,method='GET',body)=>{calls.push({path,method,body});if(method==='GET')return structuredClone(saved);if(fail)throw Error('test failure');saved={...saved,mcp:body.mcp,retain_audio:body.retain_audio,folders:saved.folders.map(f=>({...f,shared:body.shared.includes(f.id)}))};}};
 vm.runInNewContext(source.slice(source.indexOf('function mcpClientConfig')),context);
 await tick();
 assert.equal(get('mcpFolderPanel').hidden,true);
 assert.equal(get('mcpClientPanel').hidden,true);
 get('enableMcp').checked=true;get('enableMcp').listeners.change();await tick();
 assert.equal(get('mcpClientPanel').hidden,false);
 assert.equal(get('mcpAccessState').textContent,'Разрешено папок: 0');
 const cb=get('sharedFolders').querySelectorAll('input')[0];cb.checked=true;get('sharedFolders').listeners.change({target:cb});await tick();
 assert.equal(get('mcpAccessState').textContent,'Разрешено папок: 1');
 get('mcpClient').value='claude';get('mcpClient').listeners.change();await get('copyMcpConfig').listeners.click();
 assert.equal(calls.filter(c=>c.method==='PUT').length,2);
 assert.equal(copies.length,1);assert.deepEqual(JSON.parse(copies[0][1]),{mcpServers:{svodka:{command:'demo',args:['--mcp','demo.db']}}});
 fail=true;get('enableMcp').checked=false;get('enableMcp').listeners.change();await tick();
 assert.equal(get('enableMcp').checked,true);
 assert.equal(get('mcpFolderPanel').hidden,false);
 assert.match(get('mcpStatus').textContent,/Не удалось сохранить/);
 fail=false;get('enableMcp').checked=false;get('enableMcp').listeners.change();await tick();
 assert.equal(get('mcpAccessState').textContent,'Выключено');assert.equal(get('mcpClientPanel').hidden,true);
 assert.match(get('mcpRemembered').textContent,/Запомнено папок: 1/);
 assert.equal(saved.mcp,false);assert.equal(saved.folders[0].shared,true);
});
