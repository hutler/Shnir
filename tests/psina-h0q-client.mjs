import assert from 'node:assert/strict'
import {createHash,X509Certificate} from 'node:crypto'
import {readFileSync} from 'node:fs'
import {createRequire} from 'node:module'
import {join,resolve} from 'node:path'
import {startWeb} from '../suite/web.mjs'

// Only called in disposable PSina labs. No external URLs or credentials.
export async function clientCheck({site,lab,artist,web,listen,data,ins,exchange,f,login,check,
  summary,detail,baseline,setStage}){
  setStage('client_grants')
  await site.grant(baseline?[summary]:[summary,detail])
  const active=async()=>{
    assert.equal(await check(summary),true)
    assert.equal(await check(detail),!baseline)
  }
  await active()
  const {adapter}=ins
  const auth=await adapter.signIn(site,login)
  const counts={items:[{severity:'error',count:2}]}
  assert.deepEqual(await auth.run('summary'),counts)
  const archive=async archived=>{
    const r=await exchange('https://'+listen+'/api/v1/projects/tide',lab.ca,'PATCH',
      {Authorization:'Bearer '+f.admin,'Content-Type':'application/json'},JSON.stringify({archived}))
    assert.equal(r.status,200)
    assert.deepEqual(JSON.parse(r.raw),{archived})
  }
  setStage('client_browser')
  const {chromium}=createRequire(resolve('package.json'))('playwright-core')
  const cert=readFileSync(join(data,'cert.pem')),key=readFileSync(join(data,'key.pem'))
  const pin=createHash('sha256').update(new X509Certificate(cert).publicKey.export({
    format:'der',type:'spki'})).digest('base64')
  const close=await startWeb({site,adapter,origin:web,cert,key})
  let browser
  try{
    browser=await chromium.launch({channel:'chrome',headless:true,
      args:['--ignore-certificate-errors-spki-list='+pin,'--no-proxy-server']})
    const context=await browser.newContext()
    const pair=artist.client.cookie,name='__Host-psina'
    assert.ok(pair.startsWith(name+'='))
    await context.addCookies([{name,value:pair.slice(name.length+1),url:lab.base+'/',
      secure:true,httpOnly:true,sameSite:'Lax'}])
    const page=await context.newPage()
    page.setDefaultTimeout(12000)
    const forbidden=[f.files,f.northEvent].flatMap(o=>[o.event,o.marker,o['private-dump'],o['private-log']])
    forbidden.push(artist.id,f.admin,f.operator,login.accessToken,'private-dump','private-log',
      'content_base64','attachment','stacktrace','screenshot','exception','payload','event_id','minidump','/evidence/')
    function safe(value){
      for(const field of forbidden)assert.ok(field&&!value.includes(field))
    }
    const emptyStorage=async()=>{
      assert.equal(new URL(page.url()).origin,web)
      assert.deepEqual(await page.evaluate(async()=>[
        localStorage.length,sessionStorage.length,(await caches.keys()).length,
        (await indexedDB.databases()).length,(await navigator.serviceWorker.getRegistrations()).length
      ]),[0,0,0,0,0])
    }
    // Use normal navigations. Playwright routing would disable Chromium's HTTP cache.
    async function read(path,status,expected){
      let body,headers
      if(path==='/export'){
        // A CSV download is not a document navigation. Use the same session and lab CA.
        const Cookie=(await context.cookies(web)).map(c=>c.name+'='+c.value).join('; ')
        const res=await exchange(web+path,lab.ca,'GET',{Cookie})
        assert.equal(res.status,status)
        body=res.raw
        headers=res.headers
      }else{
        const res=await page.goto(web+path)
        assert.equal(res.url(),web+path)
        assert.equal(res.status(),status)
        body=await res.text()
        headers=await res.allHeaders()
      }
      assert.equal(headers['cache-control'],'no-store')
      safe(body)
      const {'content-disposition':disposition,...rest}=headers
      assert.equal(disposition,path==='/export'&&status===200?'attachment; filename="summary.csv"':undefined)
      safe(JSON.stringify(rest))
      if(expected)assert.deepEqual(JSON.parse(body),expected)
      else if(path==='/export')assert.equal(body,'severity,count\nerror,2\n')
      else assert.ok(body.includes('<td>error</td><td>2</td>'))
    }
    const aggregate=async()=>{
      await read('/',200)
      await read('/summary',200,counts)
      await read('/search?severity=error',200,counts)
      await read('/export',200)
    }
    const denied={error:'denied'}
    const closed=async()=>{
      await read('/issues/'+f.files.event,403,{error:'unsupported_operation',required:'detail.read'})
      await read('/api/v1/projects/tide/events/'+f.files.event+'/attachments/private-dump',403,denied)
    }
    setStage('client_login')
    await page.goto(web+'/login',{waitUntil:'commit'})
    await page.waitForURL(web+'/')
    setStage('client_summary')
    await aggregate()
    await closed()
    await emptyStorage()

    setStage('local_archive')
    await archive(true)
    try{
      setStage('local_block')
      await active()
      await assert.rejects(auth.run('summary'),{code:'denied'})
      await assert.rejects(adapter.signIn(site,login),{code:'denied'})
      await read('/summary',403,denied)
      await active()
    }finally{await archive(false)}
    setStage('local_restore')
    await active()
    assert.deepEqual(await auth.run('summary'),counts)
    await read('/summary',200,counts)

    if(!baseline){
      setStage('client_detail_revoked')
      await site.revoke(detail)
      assert.equal(await check(detail),false)
      assert.equal(await check(summary),true)
      await aggregate()
      await closed()
      await emptyStorage()
    }
    setStage('client_summary_revoked')
    await site.revoke(summary,{offline:true})
    assert.equal(await check(summary),false)
    // Probe before a fresh 403 could replace a previously cached success.
    setStage('client_cache')
    await context.setOffline(true)
    try{
      const tab=await context.newPage()
      for(const path of ['/summary','/search?severity=error','/']){
        await assert.rejects(tab.goto(web+path,{timeout:5000}),/ERR_INTERNET_DISCONNECTED|ERR_CACHE_MISS/)
      }
    }finally{await context.setOffline(false)}
    setStage('client_errors')
    for(const path of ['/summary','/search?severity=error','/export','/'])await read(path,403,denied)
    await closed()
    await emptyStorage()
    await site.sync()
    await site.setMode('standalone')
  }finally{
    try{await browser?.close()}finally{await close()}
  }
}
