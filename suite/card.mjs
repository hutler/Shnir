// This document never contains issue data. Fetch a fresh projection for each
// view, discard it on hide, and ignore late completions of previous reads.
function client(){
  const form=document.querySelector('#lookup'),input=form.querySelector('input')
  const rows=document.querySelector('dl'),notice=document.querySelector('[role=status]')
  const related=document.querySelector('nav')
  const labels={installation_id:'Установка',project_id:'Проект',local_project:'Проект Shnir',
    issue_id:'Проблема',kind:'Тип',severity:'Уровень',status:'Состояние',count:'События',
    first_seen:'Впервые',last_seen:'Последний раз',revision:'Версия карточки'}
  const valid=id=>/^[a-f0-9]{32}$/.test(id)
  let timer,pending,epoch=0,selected=location.pathname.split('/')[2]||''
  function clear(message){
    ++epoch
    pending?.abort()
    clearTimeout(timer)
    rows.replaceChildren()
    related.replaceChildren()
    input.value=''
    notice.textContent=message
  }
  async function load(){
    if(!valid(selected)||document.hidden)return
    const generation=epoch
    pending=new AbortController()
    const deadline=setTimeout(()=>pending.abort(),2500)
    try{
      const response=await fetch('/issues/'+selected,{signal:pending.signal,cache:'no-store',redirect:'error'})
      if(!response.ok)throw Error()
      const data=await response.json()
      if(generation!==epoch||document.hidden)return
      if(data.issue_id!==selected)throw Error()
      const contents=document.createDocumentFragment()
      for(const [key,label] of Object.entries(labels)){
        const title=document.createElement('dt'),value=document.createElement('dd')
        title.textContent=label
        value.textContent=key.endsWith('_seen')?new Date(data[key]*1000).toLocaleString('ru-RU'):data[key]
        contents.append(title,value)
      }
      rows.replaceChildren(contents)
      if(data.related===true){
        if(!related.querySelector('a')){
          related.replaceChildren()
          for(const [name,label] of [['smelter','Сборка и попытка в Smelter'],['lode','Исходник в Lode']]){
            if(data.targets&&!data.targets.includes(name))continue
            const link=document.createElement('a')
            link.href='/issues/'+selected+'/open/'+name
            link.textContent=label
            related.append(link)
          }
        }
      }else related.textContent='Переходы недоступны. Для этой версии карточки нет подтверждённой связки с Lode и Smelter.'
      notice.textContent='Доступ подтверждён'
      timer=setTimeout(load,1500)
    }catch{
      if(generation===epoch){
        selected=''
        clear('Карточка недоступна. Проверьте права и подключение.')
        history.replaceState(null,'','/card')
      }
    }finally{clearTimeout(deadline)}
  }
  form.addEventListener('submit',event=>{
    event.preventDefault()
    selected=input.value.trim()
    clear('Проверяем доступ…')
    history.replaceState(null,'','/card')
    load()
  })
  const hide=()=>clear('Карточка скрыта')
  addEventListener('pagehide',hide)
  addEventListener('offline',hide)
  addEventListener('pageshow',e=>{if(e.persisted){hide();load()}})
  document.addEventListener('visibilitychange',()=>{
    if(document.hidden)hide()
    else load()
  })
  load()
}

export function cardPage(nonce){
  return `<!doctype html><html lang="ru"><meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>Shnir · Карточка проблемы</title>
  <style>body{background:#121b25;color:#eff4fa;margin:8vh auto;max-width:42rem;padding:0 6%;font:16px/1.5 system-ui}
  header,#lookup{display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap}
  input,button{padding:.65rem .85rem;border-radius:6px;border:1px solid #53677d;background:#182736;color:inherit;font:inherit}
  input{flex:1;min-width:0;font:15px monospace}button{cursor:pointer}#lookup button{color:#102a2a;background:#7edac7}
  dl{display:grid;grid-template-columns: minmax(7rem,1fr) 2fr}dt,dd{margin:0;padding:.6rem 0;border-bottom:1px solid #354556;overflow-wrap:anywhere}
  dt,p,nav{color:#bbcadc}header,a{color:#7edac7}nav{display:flex;gap:1em;flex-wrap:wrap}</style>
  <header>Shnir · PSina<form method="post" action="/logout"><button>Выйти</button></form></header>
  <h1>Карточка проблемы</h1><label for="issue">Идентификатор проблемы</label>
  <form id="lookup" autocomplete="off"><input id="issue" required minlength="32" maxlength="32" pattern="[a-f0-9]{32}" spellcheck="false">
  <button>Открыть</button></form><p role="status"></p><dl></dl><nav aria-label="Связанные материалы"></nav>
  <script nonce="${nonce}">(${client.toString()})()</script></html>`
}
