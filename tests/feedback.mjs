import assert from 'node:assert/strict'
import {existsSync, readFileSync, rmSync} from 'node:fs'
import {join} from 'node:path'
import {DatabaseSync} from 'node:sqlite'
import {chromium} from '../web/node_modules/playwright-core/index.mjs'
import {api,cli,data,init,keyfile,P,srv,start,stop,tmp,tokens,url} from './live.mjs'

let browser,db
try {
  init()
  await start()
  cli('admin','projects','create','tide','Tide')
  cli('admin','projects','create','other','Other')
  for(const [actor,role,...flags] of [['tester','tester'],['second','tester'],['reviewer','reviewer'],
    ['reader','reader','--raw'],['agent','agent','--owner','qa'],['sender','ingest','--trusted-sessions']]){
    cli('admin','token','issue','tide',actor,role,'--out',keyfile(actor),...flags)
    tokens[actor]=readFileSync(keyfile(actor),'utf8').trim()
  }
  const route=P+'/feedback',events=P+'/events'
  const launch={schema_version:1,event_id:'start',occurred_at:new Date().toISOString(),kind:'session_start',
    build_id:'b',session_id:'play-1',channel:'qa',severity:'info',environment:'game'}
  await api('sender',events,'POST',launch,202)
  await api('sender',events,'POST',{...launch,event_id:'other',kind:'feedback',message:'bypass'},400)
  const base={submission_id:'r1',session_id:'play-1',consent:true,message:'tide only'}
  const screenshot={width:1,height:1,rgb:'AQID'}
  for(const patch of [{consent:false},{message:' '},{message:'a'.repeat(2001)},{screenshot},
    {screenshot_consent:true,screenshot:{...screenshot,width:2}}]){
    await api('tester',route,'POST',{...base,...patch},400)
  }
  await api('agent',route,'GET',undefined,403)
  await api('reader',route,'POST',base,403)
  await api('admin','/projects/other/feedback','POST',base,404)
  await api('tester','/projects/other/feedback','GET',undefined,404)
  const stats=()=>api('reader',P+'/operations/get_crash_statistics','POST',{build_id:'b'})
  const before=await stats()
  const executablePath=[process.env.SHNIR_CHROME,'C:/Program Files/Google/Chrome/Application/chrome.exe','C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe','/usr/bin/google-chrome','/usr/bin/chromium','/usr/bin/chromium-browser'].find(p=>p&&existsSync(p))
  browser=await chromium.launch({executablePath})
  const page=await browser.newPage({ignoreHTTPSErrors:true,viewport:{width:360,height:800}})
  page.setDefaultTimeout(5000)
  const sid='bcf5f55dfe764e27ab8bb71a7f20557c'
  await page.goto(url+'/#project=tide&view=feedback&session_id='+sid)
  await page.getByLabel('Access token').fill(tokens.tester)
  await page.getByRole('button',{name:'Sign in'}).click()
  await page.getByText('No feedback yet.').waitFor()
  assert.equal(await page.getByLabel('Session ID',{exact:true}).inputValue(),sid)
  const png=await page.evaluate(()=>{
    const c=document.createElement('canvas')
    c.width=640;c.height=360
    c.getContext('2d').fillRect(0,0,20,20)
    return c.toDataURL().split(',')[1]
  })
  const posts=[]
  page.on('request',r=>{if(r.method()==='POST')posts.push(r.postDataJSON())})
  const send=page.getByRole('button',{name:'Send feedback'})
  for(const cancel of [true,false]){
    await page.getByLabel('Session ID',{exact:true}).fill('play-1')
    await page.getByLabel('What happened?').fill('Window freezes')
    await page.getByLabel('Optional screenshot').setInputFiles({name:'private-name.png',mimeType:'image/png',buffer:Buffer.from(png,'base64')})
    await page.getByLabel('Screenshot preview').waitFor()
    await page.getByLabel(/Share this text/).check()
    assert.equal(await send.isDisabled(),true)
    await page.getByLabel(/Share this preview/).check()
    if(cancel){
      await page.getByRole('button',{name:'Cancel'}).click()
      assert.equal(posts.length,0)
      assert.deepEqual((await api('reviewer',route)).items,[])
    }else await send.click()
  }
  await page.getByText('Window freezes',{exact:true}).waitFor()
  assert.equal(posts.length,1)
  assert.ok(!JSON.stringify(posts).includes('private-name'))
  const [item]=(await api('reviewer',route)).items
  const path=events+'/'+item.event_id,file=path+'/attachments/preview'
  assert.equal(item.screenshot,'available')
  assert.equal((await api('tester',route)).items[0].screenshot,'restricted')
  assert.deepEqual((await api('admin','/projects/other/feedback')).items,[])
  assert.equal((await api('tester',route,'POST',posts[0])).event_id,item.event_id)
  assert.equal((await api('reviewer',route)).items.length,1)
  for(const actor of ['reader','tester','agent','admin'])await api(actor,file,'GET',undefined,403)
  const bytes=await api('reviewer',file)
  assert.equal(bytes.subarray(1,4).toString(),'PNG')
  assert.equal(bytes.readUInt32BE(16),320)
  assert.equal(bytes.readUInt32BE(20),180)
  assert.ok(!JSON.stringify(await api('agent',path)).includes('Window freezes'))
  await api('admin',path+'/reprocess','POST',{},409)
  await api('second',route+'/'+item.event_id,'DELETE',{},403)
  assert.deepEqual((await stats()).summary,before.summary)
  db=new DatabaseSync(join(data,'shnir.db'))
  const age=days=>db.prepare('UPDATE events SET accepted=unixepoch()-? WHERE id=?').run(days*86400,item.event_id)
  age(8)
  await api('reviewer',file,'GET',undefined,404)
  cli('admin','cleanup','--apply')
  const aged=(await api('reviewer',route)).items[0]
  assert.equal(aged.screenshot,'expired')
  assert.equal(aged.message,'Window freezes')
  age(31)
  await api('reader',path,'GET',undefined,410)
  cli('admin','cleanup','--apply')
  assert.deepEqual((await api('reader',route)).items,[])
  const second=await api('tester',route,'POST',{...base,screenshot,screenshot_consent:true})
  const name=db.prepare("SELECT path FROM files WHERE id=?").get(second.event_id).path
  await page.reload()
  page.once('dialog',d=>d.accept())
  await page.getByRole('button',{name:'Delete feedback'}).click()
  await page.getByText('No feedback yet.').waitFor()
  assert.equal(existsSync(join(data,'blobs',name)),false)
  await api('tester',route,'POST',{...base,screenshot,screenshot_consent:true},409)
  await api('tester',route,'POST',{...base,submission_id:'text'})
  assert.equal((await api('reader',route)).items[0].screenshot,'none')
  assert.equal(db.prepare('SELECT count(*) n FROM issues').get().n,0)
  assert.equal(db.prepare('SELECT count(*) n FROM jobs').get().n,0)
  console.log('Feedback OK: preview, cancel, consent, retry, project isolation, screenshot role, agent redaction, expiry, deletion, statistics')
} finally {
  db?.close()
  await browser?.close()
  await stop(srv)
  rmSync(tmp,{recursive:true,force:true})
}
