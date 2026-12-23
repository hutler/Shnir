// Native Codex App Server, temporary home, no model turns and no user configuration.
import {spawn,execFileSync} from 'node:child_process'
import {createInterface} from 'node:readline'
import {mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs'
import {resolve,join} from 'node:path'
import {setTimeout as delay} from 'node:timers/promises'
import assert from 'node:assert/strict'
import {api,cli,data,exe,init,keyfile,P,srv,start,stop,tmp,tokens,until,url} from './live.mjs'

const home=join(tmp,'codex'),client=process.env.CODEX_CLI||'codex'
const bin=process.argv[2]?resolve(process.argv[2]):exe
const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|SystemRoot|ComSpec|PATHEXT|TEMP|TMP|LANG|LOCALAPPDATA|USERPROFILE|HOME)$/i.test(k)))
env.CODEX_HOME=home
let child,seq=0
const waiting=new Map()
function request(method,params){
 const id=++seq
 return new Promise((ok,fail)=>{
   const timer=setTimeout(()=>fail(Error('Timeout '+method)),30000)
   waiting.set(id,result=>{
     clearTimeout(timer)
     if(result.error)fail(Error(method+' '+String(result.error.code)+' '+result.error.message.slice(0,200)))
     else ok(result.result)
   })
   child.stdin.write(JSON.stringify({id,method,params})+'\n')
 })
}
try{
 init();await start()
 cli('admin','projects','create','tide','QA')
 for(const [a,role,...flags] of [['bot','agent','--owner','qa','--propose'],['sender','ingest'],['operator','operator']]){
   cli('admin','token','issue','tide',a,role,'--out',keyfile(a),...flags)
   tokens[a]=readFileSync(keyfile(a),'utf8').trim()
 }
 const event=JSON.parse(readFileSync('examples/event.json'))
 await api('sender',P+'/events','POST',event,202)
 const issue=await until(async()=>(await api('bot',P+'/issues')).items[0])
 mkdirSync(home)
 const args=['--server',url,'--ca',join(data,'cert.pem'),'--token-file',keyfile('bot'),'mcp']
 writeFileSync(join(home,'config.toml'),'[mcp_servers.shnir]\ncommand = '+JSON.stringify(bin)+'\nargs = '+JSON.stringify(args)+'\n')
 console.log(execFileSync(client,['--version'],{env,encoding:'utf8',windowsHide:true}).trim())
 child=spawn(client,['app-server'],{env,windowsHide:true,stdio:['pipe','pipe','ignore']})
 createInterface({input:child.stdout}).on('line',line=>{
   const msg=JSON.parse(line)
   if(!msg.method&&waiting.has(msg.id)){waiting.get(msg.id)(msg);waiting.delete(msg.id)}
 })
 await request('initialize',{clientInfo:{name:'shnir-acceptance',version:'1.0'},capabilities:{experimentalApi:true}})
 child.stdin.write(JSON.stringify({method:'initialized'})+'\n')
 const listing=await request('mcpServerStatus/list',{})
 const server=listing.data.find(v=>v.name==='shnir')
 assert.ok(server?.tools?.get_context)
 assert.ok(server.tools.propose_diagnosis && !server.tools.ask)
 const {thread}=await request('thread/start',{cwd:home,ephemeral:true,approvalPolicy:'never',sandbox:'read-only'})
 const call=async(tool,input={})=>request('mcpServer/tool/call',{threadId:thread.id,server:'shnir',tool,arguments:{project_id:'tide',...input}})
 const ref={issue_id:issue.issue_id,event_id:event.event_id}
 let ctx
 for(let i=0;i<20;i++){
   try{ctx=await call('get_context',ref);break}catch(e){if(i===19)throw e;await delay(400)}
 }
 assert.ok(ctx.structuredContent?.snapshot_id)
 const params={...ref,snapshot_id:ctx.structuredContent.snapshot_id,idempotency_key:'ax',
   hypothesis:'Check inventory removal',evidence_refs:['f0'],verification_steps:['Repeat with an empty inventory']}
 const {structuredContent:proposal}=await call('propose_diagnosis',params)
 assert.ok(proposal.proposal_id)
 assert.equal((await call('propose_diagnosis',params)).structuredContent.proposal_id,proposal.proposal_id)
 assert.equal(cli('operator','review','tide',proposal.proposal_id,'rejected','--revision','1','--reason','Test only').status,'rejected')
 cli('admin','token','revoke','tide','bot')
 const denied=await call('get_context',ref).catch(()=>null)
 assert.ok(denied===null||denied.isError)
 console.log('Codex native MCP OK: tools, context, proposal, replay, review, revocation; no model turn')
}finally{
 for(const f of waiting.values())f({error:{code:-1,message:'closed'}})
 if(child)child.stdin.end()
 await delay(1500)
 await stop(child);await stop(srv)
 rmSync(tmp,{recursive:true,force:true,maxRetries:12,retryDelay:250})
}
