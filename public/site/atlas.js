function terrain(){
 const lines=Array.from({length:30},(_,i)=>{
 let d=''
 for(let x=0;x<=250;x+=2){
 const y=97+i*3.7-54*Math.exp(-(((x-188+i*2)/51)**2))-28*Math.exp(-(((x-20-i*1.4)/45)**2))+6*Math.sin(x/21+i/5)+3*Math.sin(x/10-i/7)
 d+=(x?'L':'M')+x+' '+y.toFixed(1)
 }
 return '<path d="'+d+'" stroke="'+(i%7===0?'#dda573':'#6599d4')+'" opacity="'+(i%7===0?.46:.35)+'"/>'
 }).join('')
 return `<div class="terrain" aria-hidden="true"><svg viewBox="0 0 250 185" fill="none" stroke-width=".85">${lines}</svg></div>`
}
function paper(f){
 return `<span class="paper" style="color:${colors[f.type]}"><svg width="24" height="29" viewBox="0 0 24 29" aria-hidden="true"><path d="M4 1H15L22 8V25Q22 28 19 28H4Q1 28 1 25V4Q1 1 4 1" fill="currentColor" fill-opacity=".14" stroke="currentColor" stroke-opacity=".65"/><path fill="currentColor" d="M15 1V6Q15 8 17 8H22Z"/><g transform="translate(4.5 10) scale(.59)" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"><path d="${paths[f.type]}"/></g></svg></span>`
}
function dashboard(){
 const stats=[['Indexed storage','428.6 <small>GB</small>','+4.2%','Storage map','drive'],['Files','128,492','+836','Explorer','Document'],['Folders','6,284','+42','Settings','Explorer'],['Large files','184','≥ 1 GB','Intelligence','Intelligence']]
 const types=['Video','Archive','Audio','Image','Document']
 const shares=[49,37,7,5,2]
 let offset=0
 const arcs=types.map((type,i)=>{
 const start=offset;offset+=shares[i]
 return `<circle cx="110" cy="110" r="86" stroke="${colors[type]}" stroke-width="22" pathLength="100" stroke-dasharray="${shares[i]-.65} 100" transform="rotate(${-90+start*3.6} 110 110)" onmouseenter="readShare(${i})" onclick="go('Storage map',-1,'${type}')"/>`
 }).join('')
 window.readShare=i=>{
 const selected=i>=0
 $('.dial div').innerHTML=selected?`<strong>${(428.6*shares[i]/100).toFixed(1)} GB</strong>${types[i]}`:'<strong>428.6</strong>GB indexed'
 document.querySelectorAll('.dial circle').forEach((c,j)=>c.style.opacity=!selected||j===i?1:.3)
 }
 return `<div class="stats">${stats.map(([label,val,tag,p,k],i)=>btn(`<div class="row">${icon(k,16)}${label}</div><div class="number"><span>${val}</span><span class="tag ${i===3?'neutral':''}" title="${i===3?'File size threshold':'Change over 7 days'}">${tag}</span></div>`,`go('${p}')`,'stat')).join('')}</div>
 <div class="graphs"><section class="panel" id="chart"></section><section class="panel">
 <div class="row"><h2>Storage by type</h2><div class="end">${ib('next','Explore storage map',"go('Storage map')")}</div></div>
 <div class="breakdown" onmouseleave="readShare(-1)"><div class="dial"><svg viewBox="0 0 220 220" fill="none" aria-hidden="true">${arcs}${Array.from({length:100},(_,i)=>`<path stroke="#a1bce0" stroke-opacity=".4" d="M110 4v${i%5?2:5}" transform="rotate(${i*3.6} 110 110)"/>`).join('')}</svg><div><strong>428.6</strong>GB indexed</div></div>
 <div class="key">${types.map((t,i)=>`<button onfocus="readShare(${i})" onblur="readShare(-1)" onmouseenter="readShare(${i})" onclick="go('Storage map',-1,'${t}')"><i style="--c:${colors[t]}"></i>${['Videos','Archives','Audio','Images','Documents'][i]}<b>${shares[i]}%</b></button>`).join('')}</div></div>
 </section></div>${listing()}`
}
function drawHistory(){
 const series=[
 [411.3,412,412.1,413.4,413.8,413.6,416.9,417.4,416.5,415.6,415.8,417.8,419.8,420.2,420.9,420.6,419.1,419,421.7,425.8,426.2,424.3,424.5,427.6,428.6],
 [383,383.8,384.2,390,391,393,392,391,392,398,397,402,404,403,401,401,404,409,408,409,410,407,409,411.3,413.8,416.5,419.8,419.1,426.2,424.5,428.6],
 [292,298,299,315,318,311,307,324,329,330,346,352,350,343,340,360,365,368,383,391,404,409,419,428.6]][period]
 const min=[408,380,280][period],step=[6,14,40][period],duration=[6,30,153][period],n=series.length-1
 const point=i=>[i*1000/n,200-(series[i]-min)*50/step]
 const date=i=>new Date(Date.UTC(2026,11,18)-(1-i/n)*duration*86400000)
 const fmt=(i,full=false)=>date(i).toLocaleString('en-US',{timeZone:'UTC',month:'short',day:period===2&&!full?undefined:'numeric',hour:full&&!period?'numeric':undefined})
 let d='M'+point(0)
 for(let i=1;i<=n;i++){
 const [x,y]=point(i),[a,b]=point(i-1)
 d+=' C'+(a+400/n)+' '+b+' '+(x-400/n)+' '+y+' '+x+' '+y
 }
 const count=period?5:6
 $('#chart').innerHTML=`<div class="row"><h2>Storage history</h2><span class="tag">+${(428.6-series[0]).toFixed(1)} GB</span><div class="tabs end">${['7d','30d','6m'].map((s,i)=>btn(s,`period=${i};drawHistory()`,period===i?'on':'')).join('')}</div></div>
 <div class="history" role="slider" aria-label="Indexed storage over time" tabindex="0" aria-valuemin="0" aria-valuemax="${n}">
 ${[0,1,2,3,4].map(i=>`<div class="rule" style="bottom:${i*25}%"><span>${min+i*step} GB</span></div>`).join('')}
 <svg viewBox="0 0 1000 200" preserveAspectRatio="none"><defs><linearGradient id="sky" x2="0" y2="1"><stop stop-color="#589ffb" stop-opacity=".38"/><stop offset="1" stop-color="#498ff7" stop-opacity=".015"/></linearGradient></defs><path fill="url(#sky)" d="${d} L1000 200 H0Z"/><path d="${d}" fill="none" stroke="#84bcff" stroke-width="2.3" vector-effect="non-scaling-stroke"/></svg>
 ${Array.from({length:count+1},(_,i)=>`<span class="tick" style="left:${i*100/count}%">${fmt(i*n/count)}</span>`).join('')}
 <div class="cursor"><b></b></div><div class="tip"></div></div>`
 const plot=$('.history'),tip=$('.tip')
 let index
 function scrub(i){
 index=Math.max(0,Math.min(n,i))
 const [x,y]=point(index),value=series[index].toFixed(1)+' GB'
 $('.cursor').style.left=x/10+'%';$('.cursor b').style.top=y/2+'%'
 tip.style.left=x/10+'%';tip.style.transform=x>550?'translateX(calc(-100% - 14px))':'translateX(14px)'
 tip.innerHTML=value+'<small>'+fmt(index,true)+'</small>'
 plot.setAttribute('aria-valuenow',index);plot.setAttribute('aria-valuetext',fmt(index,true)+' '+value)
 }
 plot.onpointermove=plot.onpointerdown=e=>scrub(Math.round(n*(e.clientX-plot.getBoundingClientRect().left)/plot.clientWidth))
 plot.onkeydown=e=>{const next={ArrowLeft:index-1,ArrowRight:index+1,Home:0,End:n}[e.key];if(next!==undefined){e.preventDefault();scrub(next)}}
 scrub(Math.round(n*.62))
}
function inspect(id){
 const f=files[id]
 const list=page==='Assistant'?assistantFiles:page==='Storage map'?matches().sort((a,b)=>b.size-a.size):matches()
 const i=list.indexOf(f)
 const step=(delta,label)=>btn(label,`inspect(${list[(i+delta+list.length)%list.length].id})`)
 show('File details',`<div class="specimen">${paper(f)}</div><h2>${f.name}</h2>
 <dl><dt>Type</dt><dd>${f.type} · ${f.name.split('.').pop().toUpperCase()}</dd><dt>Size</dt><dd>${size(f)}</dd><dt>Modified</dt><dd>${f.date}</dd><dt>Path</dt><dd>${f.path}</dd></dl>
 <div class="row">${btn('Show location '+icon('next',14),`go('Explorer',${f.r})`,'pill primary')}${btn('Similar files',`go('Explorer',-1,'${f.type}')`)}</div>
 ${list.length>1?`<div class="row">${step(-1,'← Previous')}<span class="muted">${i+1} of ${list.length}</span><div class="end">${step(1,'Next →')}</div></div>`:''}`)
 modal.onkeydown=e=>{if(e.key==='ArrowLeft'||e.key==='ArrowRight'){e.preventDefault();inspect(list[(i+(e.key==='ArrowLeft'?-1:1)+list.length)%list.length].id)}}
}


const paths={
Overview:'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z',
Explorer:'M2 7V5a2 2 0 012-2h5l3 3h8a2 2 0 012 2v10a2 2 0 01-2 2H4a2 2 0 01-2-2V7ZM2 9h20',
'Storage map':'M3 4h18v16H3z M12 4v16m0-9h9m-5 0v9',
Intelligence:'M4 20v-7m6 7V5m6 15V9m5 11V3',
Assistant:'M10 3Q11 12 19 13Q11 14 10 22Q9 14 1 13Q9 12 10 3ZM19 1v7m-3.5-3.5h7',
Activity:'M3 11a9 9 0 119 10 9 9 0 01-8-5M3 5v6h6m3-4v6l4 2',
Settings:'M10 2h4l1 3 2 1 3-.4 2 3-2 3v1l2 3-2 3-3-.5-2 1-1 3h-4l-1-3-2-1-3 .5-2-3 2-3v-1l-2-3 2-3 3 .4 2-1z M15.5 12a3.5 3.5 0 11-7 0 3.5 3.5 0 017 0',
side:'M3 4h18v16H3z M9 4v16',search:'M17 17l5 5M18 10a8 8 0 11-16 0 8 8 0 0116 0',
next:'M9 5l7 7-7 7',close:'M6 6l12 12M18 6L6 18',down:'M5 9l7 7 7-7',
Video:'M3 5h13v14H3z M16 10l6-4v12l-6-4z',Image:'M3 3h18v18H3z M3 17l6-6 4 4 3-3 5 5M15 8h1',
Document:'M5 2h9l5 5v15H5z M14 2v6h5M9 12h6m-6 4h5',Archive:'M2 4h20v5H2z M4 9v12h16V9M10 13h4',
Audio:'M9 17V6l12-3v12M9 17a3 3 0 11-6 0 3 3 0 016 0M21 15a3 3 0 11-6 0 3 3 0 016 0',
list:'M3 6h1m4 0h13M3 12h1m4 0h13M3 18h1m4 0h13',more:'M11 5h1m-1 7h1m-1 7h1',drive:'M2 14l3-10h14l3 10v6H2zM2 14h20M6 17h1m3 0h1'}
const icon=(k,s=18)=>`<svg width="${s}" height="${s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${k==='more'?3:1.65}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${paths[k]}"/></svg>`
const $=s=>document.querySelector(s), modal=$('dialog'), pages=Object.keys(paths).slice(0,7)
const roots=['Projects','Downloads','Documents','Media']
const files=[
['Coastline_final.mp4',0,4.8,'Video'],['Design assets.zip',1,1.24,'Archive'],['Quarterly review.pdf',2,.008,'Document'],['Alpine dusk.png',3,.024,'Image'],['Studio session.wav',3,.35,'Audio'],['Brand guidelines.pdf',0,.014,'Document'],
['Launch film.mov',0,86,'Video'],['Footage backup.zip',1,62,'Archive'],['North Sea.mov',3,49,'Video'],['Render passes.zip',0,39,'Archive'],['Interview 02.mp4',3,32,'Video'],['Product photos.zip',1,28,'Archive'],['Session 04.wav',3,19,'Audio'],['Textures.zip',0,14,'Archive'],['Reference.mov',1,12,'Video'],['Lake study.tif',3,3,'Image'],['Annual report.pdf',2,.1,'Document'],['Research.zip',2,8,'Archive'],['Workshop.mp4',2,17,'Video'],['Field recordings.wav',3,7,'Audio'],['Intro.mov',0,6,'Video'],['Archive.zip',2,4,'Archive'],['Portrait.tif',1,.9,'Image'],['Exhibit.pdf',2,.17,'Document']
].map(([name,r,size,type],id)=>({name,r,location:roots[r],size,type,id,date:['2 min ago','18 min ago','42 min ago','1 hour ago','3 hours ago','Yesterday'][id]||'Dec '+(18-Math.floor(id/2))+', 2026',path:'D:\\'+roots[r]+'\\'+name}))
let assistantFiles=[]
const colors={Video:'#79b4ff',Archive:'#ecac76',Audio:'#507bac',Image:'#b4d9ff',Document:'#a6aabb'}
let page='Overview',root=-1,filter='',query='',sort='id',sortDirection=1,grid=false,period=0
if(innerWidth<960)document.body.classList.add('slim')
function go(p,r=-1,f=''){
 modal.close();page=p;root=r;filter=f;query='';sort=p==='Intelligence'?'size':'id';sortDirection=sort==='size'?-1:1
 if(innerWidth<620)document.body.classList.add('slim')
 render();window.scrollTo(0,0)
}
const btn=(label,action,cls='pill')=>`<button class="${cls}" onclick="${action}">${label}</button>`
const ib=(key,title,action)=>`<button title="${title}" aria-label="${title}" class="icon" onclick="${action}">${icon(key)}</button>`
function render(){
 const nav=(p,r=-1)=>`<button title="${r<0?p:roots[r]}" class="nav ${page===p&&root===r?'active':''}" onclick="go('${p}',${r})">${icon(p)}<span>${r<0?p:roots[r]}</span></button>`
 $('aside').innerHTML=`<div class="brand"><svg width="28" height="28" viewBox="0 0 30 30"><path fill="#aecaff" d="M1 26 13 3h5L7 26z"/><path fill="#eef3ff" d="M12 26 20 10l9 16h-6l-3-6-3 6z"/></svg><span>Atlas</span><div class="end">${ib('side','Toggle sidebar',"document.body.classList.toggle('slim')")}</div></div><nav>${pages.slice(0,6).map(p=>nav(p)).join('')}</nav><div class="caption">Locations</div>${roots.map((r,i)=>nav('Explorer',i)).join('')}${terrain()}<div class="bottom">${nav('Settings')}<div class="status row"><i class="dot"></i><span>Demo · Sample data</span></div></div>`
 $('#body').innerHTML=`<header><h1>${page}</h1><div class="end"></div><label>${icon('search',16)}<input type="search" placeholder="Search files" aria-label="Search sample files" oninput="searchFiles(this.value)"><kbd>Ctrl K</kbd></label>${btn(icon('Assistant',16)+'Ask Atlas',"go('Assistant')")}</header><div id="content"></div>`
 contentView()
}
function searchFiles(q){
 query=q;root=-1;filter='';page='Explorer';sort='id';sortDirection=1
 $('h1').textContent='Explorer';document.querySelectorAll('.nav').forEach(b=>b.classList.toggle('active',b.title==='Explorer'));contentView()
}
function contentView(){
 $('#content').innerHTML=page==='Overview'?dashboard():page==='Assistant'?assistant():page==='Settings'?settings():page==='Activity'?activity():listing()
 if(page==='Overview')drawHistory()
}


const groups=['Media','Archives','Other']
const size=f=>f.size>=1?f.size+' GB':Math.round(f.size*1000)+' MB'

function matches(){
 return files.filter(f=>(root<0||f.r===root)&&(page!=='Intelligence'||f.size>=1)&&(!filter||filter===f.type||filter===groups[f.type==='Archive'?1:f.type==='Document'?2:0])&&f.path.toLowerCase().includes(query.toLowerCase())).sort((a,b)=>sortDirection*(typeof a[sort]==='string'?a[sort].localeCompare(b[sort]):a[sort]-b[sort]))
}
function listing(){
 const recent=page==='Overview',map=page==='Storage map',items=matches()
 const select=(opts,current,action)=>`<select aria-label="${opts[0]}" onchange="${action};contentView()">${opts.map((v,i)=>`<option ${i===current?'selected':''}>${v}</option>`).join('')}</select>`
 const types=['All types',...groups,...Object.keys(colors)]
 return `<section class="panel files"><div class="row" style="flex-wrap:wrap">${recent?'<h2>Recent files</h2>':(page==='Intelligence'?'<h2>Large files ≥ 1 GB</h2>':'')+select(['All locations',...roots],root+1,"root=this.selectedIndex-1;query='';render()")}<div class="end"></div>
 ${select(types,Math.max(0,types.indexOf(filter)),"filter=this.selectedIndex?this.value:''")}
 ${recent?btn('View all '+icon('next',14),"go('Explorer',-1,filter)"):map?btn('Explorer',"go('Explorer',root,filter)"):ib(grid?'list':'Overview',grid?'List view':'Grid view','grid=!grid;contentView()')+btn('Storage map',"go('Storage map',root,filter)")}</div>
 ${!items.length?'<p style="padding:40px 0">No sample files match. Try a different location or file type.</p>':map?`<div class="map">${tree(items,1.85)}</div><p id="hint">Hover for metadata or select a file to inspect it.</p>`:grid&&!recent?`<div class="grid">${items.map(f=>btn(paper(f)+f.name+'<small>'+size(f)+'</small>',`inspect(${f.id})`,'')).join('')}</div>`:fileTable(recent?items.slice(0,6):items)}
 </section>`
}
function fileTable(list,staticHeaders=false){
 return `<table><thead><tr>${['Name','Location','Type','Size','Modified'].map((l,i)=>{
 if(staticHeaders)return '<th>'+l+'</th>'
 const key=['name','location','type','size','id'][i]
 return '<th>'+btn(l+(sort===key?(sortDirection===(i===4?1:-1)?' ↓':' ↑'):''),`sortDirection=sort==='${key}'?-sortDirection:${i===3?-1:1};sort='${key}';contentView()`,'')+'</th>'
 }).join('')}<th></th></tr></thead><tbody>${list.map(f=>`<tr onclick="inspect(${f.id})"><td><button>${paper(f)}${f.name}</button></td><td><button class="row" onclick="event.stopPropagation();go('Explorer',${f.r})">${icon('Explorer',15)}${roots[f.r]}</button></td><td>${f.type}</td><td>${size(f)}</td><td>${f.date}</td><td>${icon('more',16)}</td></tr>`).join('')}</tbody></table>`
}
const total=a=>a.reduce((n,f)=>n+f.size,0)
function tree(list,aspect){
 if(list.length===1){
 const f=list[0],desc=[f.path,size(f),f.type,f.date].join(' · ')
 return `<button class="tile" style="flex:1;--tone:${colors[f.type]};--c:color-mix(in srgb,${colors[f.type]} 55%,#192032);padding:0" title="${desc}" onfocus="document.getElementById('hint').textContent=this.title" onmouseenter="document.getElementById('hint').textContent=this.title" onclick="inspect(${f.id})"><div style="display:block;padding:12px">${f.name}<small>${size(f)}</small></div></button>`
 }
 list.sort((a,b)=>b.size-a.size)
 let k=1
 while(k<list.length-1&&total(list.slice(0,k))<total(list)*.45)k++
 const horizontal=aspect>1
 return `<div style="flex:1;flex-direction:${horizontal?'row':'column'}">${[list.slice(0,k),list.slice(k)].map(a=>{
 const ratio=total(a)/total(list)
 return `<div style="flex:${ratio}">${tree(a,aspect*(horizontal?ratio:1/ratio))}</div>`
 }).join('')}</div>`
}
function show(title,html){
 modal.innerHTML=`<div class="stack"><div class="row"><h2>${title}</h2><div class="end">${ib('close','Close','document.querySelector(\'dialog\').close()')}</div></div>${html}</div>`;if(!modal.open)modal.showModal()
}
function assistant(){
 const art=Array.from({length:76},(_,j)=>{
 const t=j/76*6.28
 let d=''
 for(let k=0;k<=180;k++){
 const a=k*Math.PI/90,r=68+14*Math.sin(3*a+t)+10*Math.cos(2*a-2*t)
 d+=(k?'L':'M')+(100+r*Math.cos(a)).toFixed(1)+' '+(100+r*Math.sin(a)*.84+13*Math.cos(t+a)).toFixed(1)
 }
 return `<path d="${d}" stroke="hsl(218 95% ${60+29*Math.sin(t)}%)"/>`
 }).join('')
 return `<div class="stack"><section class="panel ai"><svg class="art" viewBox="0 0 200 200" fill="none" stroke-width=".8" opacity=".9">${art}</svg><div class="stack" style="flex:1"><div class="row blue">${icon('Assistant')} Atlas · Read-only demo</div><h2>What would you like to find?</h2><form onsubmit="event.preventDefault();ask(this.elements.q.value)"><label><input required name="q" aria-label="Ask Atlas" placeholder="Find files by name, location or type…"><button class="pill primary">Ask ${icon('next',14)}</button></label></form><div class="row">${['Largest files','Find videos','Show archives'].map(q=>btn(q,`ask('${q}')`)).join('')}</div></div></section><div id="answer"></div></div>`
}
function ask(q){
 const terms=q.toLowerCase().split(/\s+/).filter(s=>s.length>1&&!['show','find','the','files','my','me','in','largest'].includes(s)).map(s=>s.replace(/s$/,''))
 const list=files.filter(f=>terms.every(t=>(f.path+' '+f.type).toLowerCase().includes(t))).sort((a,b)=>b.size-a.size).slice(0,5)
 assistantFiles=list
 $('#answer').innerHTML=`<section class="panel stack"><h2></h2><p>${list.length?'The '+list.length+' largest matches in the sample total '+total(list).toFixed(2)+' GB.':'No matches. Try a file name or one of the suggestions above.'}</p>${list.length?fileTable(list,true):''}</section>`
 $('#answer h2').textContent=q
}
function settings(){
 return `<section class="panel stack"><h2>Indexed locations</h2><p>Sample locations only. This browser demo has no access to your local files.</p>${roots.map((r,i)=>btn(icon('Explorer')+'D:\\'+r+'<span class="end">Browse →</span>',`go('Explorer',${i})`,'nav')).join('')}<h2>Explorer layout</h2>${btn(grid?'Grid · Switch to list':'List · Switch to grid','grid=!grid;contentView()')}</section>`
}
function activity(){
 return `<section class="panel stack"><h2>Index activity</h2>${roots.map((r,i)=>`<div class="row">${icon('drive')} ${r} · Scan finished <span class="tag">Complete</span><span class="end muted">${files[i].date}</span></div>`).join('')}</section>`
}
document.addEventListener('keydown',e=>{if(e.ctrlKey&&e.key.toLowerCase()==='k'){e.preventDefault();modal.close();$('header input').focus()}})
render()
