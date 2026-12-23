// AX: disposable TLS servers. No real credentials or administrator tokens in output.
import assert from 'node:assert/strict'
import {execFile,spawnSync} from 'node:child_process'
import {once} from 'node:events'
import {readFileSync,rmSync,writeFileSync} from 'node:fs'
import {createServer} from 'node:https'
import {join} from 'node:path'
import {promisify} from 'node:util'
import {exe,tmp,data,keyfile,args,cli,P,api,stop,start,srv,tokens,init,ca} from './live.mjs'

const origin='https://studio.example.com'
let peer
try {
  init()
  await start('--mcp-origin',origin)
  cli('admin','projects','create','tide','Tide')
  cli('admin','projects','create','other','Other')
  function grant(actor,role,...flags) {
    const result=cli('admin','token','issue','tide',actor,role,'--out',keyfile(actor),...flags)
    tokens[actor]=readFileSync(keyfile(actor),'utf8')
    return result
  }
  grant('ops','maintainer','--owner','qa')
  const bot=grant('bot','agent','--owner','ops')
  grant('foreign','agent','--owner','elsewhere')
  grant('proposer','agent','--owner','ops','--propose')
  grant('release','publisher')
  assert.deepEqual(cli('ops','whoami').scopes,['maintenance'])
  const maintenance=P+'/maintenance'
  const change=actor_id=>({action:'rotate_key',actor_id,approve:actor_id})
  for(const actor of ['proposer','foreign','ops','release']) {
    await api('ops',maintenance,'POST',change(actor),403)
  }
  await api('ops',maintenance,'POST',{...change('bot'),role:'admin'},400)
  await api('ops',maintenance,'POST',{...change('bot'),approve:'foreign'},400)
  await api('ops','/projects/other/maintenance','GET',null,404)
  await api('ops','/projects','POST',{project_id:'new',name:'New'},403)
  await api('ops',P+'/credentials','POST',{actor_id:'new',role:'maintainer',owner:'ops'},403)
  await api('ops',P+'/credentials/foreign','DELETE',null,403)
  await api('admin',P+'/credentials','POST',{actor_id:'elsewhere',role:'maintainer',owner:'qa'},409)
  await api('ops',P+'/issues','GET',null,403)
  for(const actor of ['bot','release']) await api(actor,maintenance,'GET',null,403)
  await api('ops',maintenance,'GET',null,200,{'x-shnir-session':'untrusted-text'})
  const mcp=(actor,session,status=200)=>api(actor,'/mcp','POST',{
    id:1,jsonrpc:'2.0',method:session?'tools/list':'initialize',params:{}
  },status,{origin,accept:'application/json, text/event-stream','mcp-protocol-version':'2025-11-25',
    ...session?{'mcp-session-id':session}:{}})
  await mcp('ops',null,403)
  const first=(await mcp('bot')).session
  assert((await mcp('bot',first)).result.tools.length)
  const cmd=['token','maintain','tide','bot','--approve','bot']
  const rotated=cli('ops',...cmd,'--out',keyfile('next'))
  assert.equal(rotated.expires,bot.expires)
  assert(!rotated.token)
  tokens.next=readFileSync(keyfile('next'),'utf8')
  await mcp('bot',first,401)
  assert.equal(cli('next','whoami').actor_id,'bot')
  const second=(await mcp('next')).session
  assert((await mcp('next',second)).result.tools.length)
  assert(cli('ops',...cmd,'--revoke').revoked)
  await mcp('next',second,401)
  await api('ops',maintenance,'POST',change('bot'),403)
  const log=cli('ops','maintenance','tide')
  assert.deepEqual(log.queue,{total:0,retried:0})
  assert.deepEqual(log.audit.filter(e=>e.actor_id==='ops'&&e.target==='bot').map(e=>e.action),['revoke','rotate_key'])
  assert.doesNotMatch(JSON.stringify(log),/shn_|untrusted-text|Bearer /)
  const profile=join(tmp,'profile.json'), cert=join(data,'cert.pem')
  let version='1',seen=[]
  peer=createServer({cert:ca,key:readFileSync(join(data,'key.pem'))},(req,res)=>{
    seen.push([req.url,req.headers.authorization])
    res.end(JSON.stringify(req.url.endsWith('/info')?{api_version:version,server_version:'test'}:{role:'reader',ai:false}))
  }).listen(0,'127.0.0.1')
  await once(peer,'listening')
  const base='https://127.0.0.1:'+peer.address().port
  const suite=JSON.parse(readFileSync('examples/suite.json'))
  suite.lode.origin=suite.smelter.origin=base
  writeFileSync(profile,JSON.stringify(suite))
  const other=join(tmp,'other')
  assert.equal(spawnSync(exe,['--data-dir',other,'init'],{windowsHide:true}).status,0)
  const reader=join(tmp,'reader.token')
  writeFileSync(reader,'fixture')
  async function check(name,error,trust=cert,secret=reader) {
    const params=['--json','--server',base,'--ca',trust,'--token-file',keyfile('admin'),
      'doctor','--online','--profile',profile,'--peer',name,...name==='smelter'?['--peer-token-file',secret]:[]]
    const {stdout}=await promisify(execFile)(exe,params,{windowsHide:true,timeout:15000})
      .catch(e=>{assert(error&&e.code>0);return e})
    const result=JSON.parse(stdout)
    assert.equal(result.product,name)
    assert.equal(result.error?.code,error)
    assert.equal(result.ok,!error)
  }
  await check('lode')
  await check('smelter')
  await check('smelter','peer_token_required',cert,keyfile('admin'))
  version='0'
  await check('lode','unsupported_version')
  await check('lode','unavailable',join(other,'cert.pem'))
  assert.deepEqual(seen,[['/api/v1/info',undefined],['/api/v1/access','Bearer fixture'],['/api/v1/info',undefined]])
  await new Promise(resolve=>peer.close(resolve))
  await check('smelter','unavailable')
  delete suite.smelter
  writeFileSync(profile,JSON.stringify(suite))
  await check('smelter','not_configured')
  console.log('AX passed: peer isolation, project audit, delegation, live MCP rotation and revocation')
} finally {
  if(peer?.listening) await new Promise(resolve=>peer.close(resolve))
  await stop(srv)
  rmSync(tmp,{recursive:true,maxRetries:5})
}
