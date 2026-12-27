import {cardPage} from './card.mjs'
import {createServer} from 'node:https'
import {randomBytes} from 'node:crypto'
import {once} from 'node:events'
import {bindingId,release,requireThat as need} from './profile.mjs'

const random=()=>randomBytes(32).toString('base64url')
const cookie=(key,value,seconds)=>key+'='+value+'; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age='+seconds
function read(req,key){
  const found=(req.headers.cookie??'').split(';').map(s=>s.trim()).filter(s=>s.startsWith(key+'='))
  return found.length===1?found[0].slice(key.length+1):''
}
async function body(req,type){
  need(req.headers['content-type']?.split(';')[0]===type)
  const chunks=[]
  let length=0
  for await(const part of req){
    length+=part.length
    need(length<=32768)
    chunks.push(part)
  }
  return Buffer.concat(chunks).toString('utf8')
}

function page(rows,canDetail){
  const counts=new Map(rows.map(v=>[v.severity,v.count]))
  const items=['fatal','error','warning','info'].map(name=>{
    const count=counts.get(name)??0
    need(Number.isSafeInteger(count)&&count>=0)
    return '<tr><td>'+name+'</td><td>'+count+'</td></tr>'
  })
  return '<!doctype html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'+
    '<title>Shnir · Сводка</title><style>body{background:#121b25;color:#eff4fa;margin:12vh auto;max-width:38rem;padding:0 6%;font:17px system-ui}table{width:100%;margin:2rem 0;border-collapse:collapse}td,th{text-align:left;padding:.75rem;border-bottom:1px solid #47556a}td+td,th+th{text-align:right}a{color:#7edac7}button{padding:.5rem 1rem}form{float:right}</style>'+
    '<form method="post" action="/logout"><button>Выйти</button></form>Shnir · PSina<h1>Сводка диагностики</h1>'+
    '<table><tr><th>Уровень</th><th>События</th></tr>'+items.join('')+'</table><a href="/export">Скачать CSV</a>'+
    (canDetail?' · <a href="/card">Открыть по номеру</a>':'')+'</html>'
}

// Separate origin for managed sign-in. No native credentials, proxy routes,
// arbitrary return URLs or admin commands are accepted on this listener.
export async function startWeb({site,adapter,origin,cert,key,bind,navigation}) {
  const target=new URL(origin),rp=site.rp
  const flowName='__Host-shnir-flow',sessionName='__Host-shnir-psina'
  const flows=new Map(),sessions=new Map(),revoked=new Map()
  async function handle(req,res){
    const reply=(status,data,type='application/json')=>{
      res.writeHead(status,{'Content-Type':type})
      res.end(type==='application/json'?JSON.stringify(data):data)
    }
    function redirect(location,cookies=[]){
      res.writeHead(303,{location,'Set-Cookie':cookies})
      res.end()
    }
    need(req.headers.host===target.host)
    for(const map of [flows,sessions,revoked]){
      for(const [id,row] of map)if(row.until<=Date.now())map.delete(id)
    }
    const token=read(req,sessionName),session=sessions.get(token)
    const path=req.url
    const card=adapter.details&&/^\/card(?:\/[a-f0-9]{32})?$/.test(path)
    if(req.method==='GET'&&path==='/capabilities'){
      const state=site.client.state()
      const mode=state.mode
      const ready=mode!=='standalone'&&!state.pendingAck&&!state.reconcile
      return reply(200,{product:'shnir',version:release,mode,detail:ready&&adapter.details===true,
        binding:bindingId({issuer:site.issuer,project_id:site.project,products:{shnir:{
          installation_id:site.installation,local_project:site.local_project,client_id:site.clientId}}}),
        tools:ready?['shnir_summary']:[]})
    }
    if(req.method==='GET'&&(path==='/login'||((path==='/'||card)&&!session))){
      need(flows.size<512)
      const id=random(),attempt=await rp.start()
      flows.set(id,{attempt,card:card?path:null,until:Date.now()+300000})
      return redirect(attempt.url,[cookie(flowName,id,300)])
    }
    if(req.method==='GET'&&path.startsWith('/callback?')){
      const id=read(req,flowName),flow=flows.get(id)
      flows.delete(id)
      need(flow&&sessions.size<1024)
      const credentials=await rp.finish(flow.attempt,origin+path)
      const {exp,sub,sid}=credentials.claims
      const auth=await adapter.signIn(site,credentials)
      need(!revoked.has(sid)&&exp*1000>Date.now())
      sessions.delete(token)
      const next=random()
      sessions.set(next,{auth,sid,sub,until:exp*1000,access:credentials.accessToken})
      return redirect(flow.card||(auth.detailOnly?'/card':'/'),[cookie(sessionName,next,Math.ceil(exp-Date.now()/1000)),cookie(flowName,'',0)])
    }
    if(req.method==='POST'&&path==='/backchannel'){
      const form=new URLSearchParams(await body(req,'application/x-www-form-urlencoded'))
      need(form.size===1&&form.has('logout_token'))
      const {sid,sub}=await rp.verifyLogout(form.get('logout_token'))
      revoked.set(sid,{until:Date.now()+300000})
      for(const [id,row] of sessions)if(row.sid===sid&&row.sub===sub)sessions.delete(id)
      return reply(200,{ok:true})
    }
    if(req.method==='POST'&&path==='/logout'){
      need(session&&req.headers.origin===origin)
      sessions.delete(token)
      res.setHeader('Set-Cookie',cookie(sessionName,'',0))
      const revoked=await rp.revoke(session.access).then(()=>true,()=>false)
      // push_logout advances the installation cursor. A concurrent sync can
      // have started before the revoke, so pull again after it completes.
      // A transport failure never restores the old session or permits a read.
      if(revoked){
        try{
          await site.client.sync()
          await site.client.sync()
        }catch{/* The normal sync loop will reconcile. Online checks still apply. */}
      }
      return reply(200,{signed_out:true,revoked})
    }
    if(req.method==='POST'&&path==='/machine/summary'){
      const proof=JSON.parse(await body(req,'application/json'))
      need(typeof proof?.payload==='string'&&typeof proof.signature==='string'&&Object.keys(proof).length===2)
      // Reject unrelated envelopes before forwarding. PSina verifies the original bytes.
      const p=JSON.parse(Buffer.from(proof.payload,'base64url'))
      need(p.action==='reserve'&&p.installation===site.installation&&p.project_id===site.project&&
        p.operation==='summary.read'&&p.object_type==='summary'&&p.object_id===site.local_project&&
        JSON.stringify(p.params)==='{}')
      return reply(200,await adapter.tool(site,'shnir_summary',{project:site.local_project},proof))
    }
    if(!session)return reply(401,{error:'unauthenticated'})
    if(req.method==='GET'&&adapter.details){
      if(card){
        need(session.auth.canDetail)
        const nonce=random()
        res.setHeader('Content-Security-Policy',"default-src 'none'; script-src 'nonce-"+nonce+
          "'; connect-src 'self'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'")
        return reply(200,cardPage(nonce),'text/html; charset=utf-8')
      }
      const peer=/^\/issues\/([a-f0-9]{32})\/open\/(smelter|lode)$/.exec(path)
      if(peer){
        need(session.auth.canDetail&&req.headers['sec-fetch-site']==='same-origin'&&
          req.headers['sec-fetch-mode']==='navigate')
        const confirm=async()=>{
          current()
          const card=await session.auth.run('detail',{issue:peer[1]})
          current()
          return card
        }
        if(!navigation||!navigation.has(await confirm()))return reply(403,{error:'unsupported_operation'})
        const location=await navigation.launch(peer[2],peer[1],{
          kind:'human',iss:site.issuer,sub:session.sub,sid:session.sid,until:session.until,
          installation:site.installation,clientId:site.clientId,project:site.project,local:site.local_project},confirm,
          ()=>{current();return true})
        current()
        return redirect(location)
      }
      const exact=/^\/issues\/([a-f0-9]{32})$/.exec(path)
      if(exact){
        const data=await session.auth.run('detail',{issue:exact[1]})
        current()
        if(navigation?.has(data))return reply(200,{...data,related:true,targets:navigation.names})
        return reply(200,data)
      }
    }
    if(req.method==='GET'&&/^\/(?:api\/v1\/projects\/[^/?]+\/)?(?:issues|evidence|events)(?:[/?]|$)/.test(path)&&
        !/^\/api\/v1\/projects\/[\w.-]+\/events\/[\w.-]+\/attachments\/[\w.-]+$/.test(path)){
      return reply(403,{error:'unsupported_operation',required:'detail.read'})
    }
    if(req.method!=='GET')return reply(404,{error:'not_found'})
    function current(){
      need(sessions.get(token)===session&&session.until>Date.now()&&!revoked.has(session.sid))
    }
    if(path.startsWith('/api/v1/projects/')){
      const file=await session.auth.open(path)
      current()
      res.setHeader('Content-Disposition','attachment')
      return reply(200,Buffer.from(file.content_base64,'base64'),'application/octet-stream')
    }
    if(path==='/export'){
      const data=await session.auth.run('export')
      current()
      res.setHeader('Content-Disposition','attachment; filename="summary.csv"')
      return reply(200,data.csv,'text/csv')
    }
    const query=/^\/search\?severity=(info|warning|error|fatal)$/.exec(path)
    if(!['/','/summary'].includes(path)&&!query)return reply(404,{error:'not_found'})
    const data=query?await session.auth.run('search',{q:query[1]}):await session.auth.run('summary')
    current()
    if(path==='/')return reply(200,page(data.items,session.auth.canDetail),'text/html; charset=utf-8')
    return reply(200,data)
  }
  const server=createServer({cert,key,requestTimeout:10000,headersTimeout:10000},(req,res)=>{
    res.setHeader('Cache-Control','no-store')
    // A no-referrer form POST can send Origin: null, breaking the strict
    // logout origin check. Never send issue paths to a different origin.
    res.setHeader('Referrer-Policy','same-origin')
    res.setHeader('X-Content-Type-Options','nosniff')
    res.setHeader('Content-Security-Policy',"default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'")
    handle(req,res).catch(()=>{
      if(res.headersSent)return res.destroy()
      res.writeHead(403,{'Content-Type':'application/json'}).end('{"error":"denied"}')
    })
  })
  server.listen(Number(target.port||443),bind||target.hostname)
  await once(server,'listening')
  return async()=>{
    const closed=once(server,'close')
    server.close()
    server.closeAllConnections()
    sessions.clear()
    flows.clear()
    await closed
  }
}
