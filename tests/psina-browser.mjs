import assert from 'node:assert/strict'
import {createHash,X509Certificate} from 'node:crypto'
import {createRequire} from 'node:module'

const {chromium}=createRequire(new URL('../target/psina/package.json',import.meta.url))('playwright-core')

// Ephemeral PSina session from the lab's password + TOTP login.
export async function browserCheck({lab,artist,origin,cert,nativeLogin}){
  const key=new X509Certificate(cert).publicKey.export({format:'der',type:'spki'})
  const pin=createHash('sha256').update(key).digest('base64')
  const browser=await chromium.launch({channel:'chrome',headless:true,
    args:['--ignore-certificate-errors-spki-list='+pin,'--no-proxy-server']})
  try{
    const context=await browser.newContext({serviceWorkers:'block'})
    const pair=artist.client.cookie,name='__Host-psina'
    assert.ok(pair.startsWith(name+'='))
    await context.addCookies([{name,value:pair.slice(name.length+1),url:lab.base+'/',secure:true,httpOnly:true,sameSite:'Lax'}])
    let violation=false,authorizations=0
    const observed=[]
    context.on('request',req=>{
      const u=new URL(req.url())
      if(u.origin===lab.base&&u.pathname==='/oidc/authorize')authorizations++
      if(u.pathname==='/auth/login')violation=true
      observed.push(req.allHeaders().then(headers=>{
        const cookie=headers.cookie??''
        if(u.origin!==lab.base&&cookie.includes(name+'=')||u.origin!==origin&&cookie.includes('__Host-shnir-'))violation=true
      }))
    })
    await context.route('**/*',async route=>{
      const req=route.request(),u=new URL(req.url())
      const local=u.protocol==='http:'&&u.hostname==='127.0.0.1'&&u.pathname==='/callback'
      if(![origin,lab.base].includes(u.origin)&&!local)return route.abort()
      await route.continue()
    })
    const page=await context.newPage()
    page.setDefaultTimeout(10000)
    await page.goto(origin+'/login',{waitUntil:'commit'})
    await page.waitForURL(origin+'/')
    assert.equal(await page.locator('h1').innerText(),'Сводка диагностики')
    const native=lab.command('oidc-client','native','http://127.0.0.1/callback')
    const result=await nativeLogin({issuer:lab.base,clientId:native.client_id,ca:lab.ca,
      openBrowser:async url=>{
        const terminal=await context.newPage()
        await terminal.goto(url,{waitUntil:'commit'})
      }})
    assert.ok(result.claims.sub===artist.id&&result.claims.azp===native.client_id)
    await Promise.all(observed)
    assert.equal(authorizations,2)
    assert.equal(violation,false)
    const signedOut=page.waitForResponse(r=>r.url()===origin+'/logout'&&r.request().method()==='POST')
    await page.locator('button').click()
    await page.waitForURL(origin+'/logout')
    const response=await signedOut
    assert.equal(response.status(),200)
    assert.deepEqual(await response.json(),{signed_out:true,revoked:true})
    assert.ok(!(await context.cookies(origin)).some(c=>c.name==='__Host-shnir-psina'))
    console.log('PASS Chrome, existing MFA session, web + native PKCE, isolated cookies and logout')
  }finally{await browser.close()}
}
