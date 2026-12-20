// Interactive Win64 acceptance. Select "Close Without Sending" in the UE dialog.
import {spawn} from 'node:child_process'
import {createServer} from 'node:http'
import {once} from 'node:events'
import {resolve} from 'node:path'
import {setTimeout as delay} from 'node:timers/promises'
import {mkdtempSync,rmSync} from 'node:fs'
import assert from 'node:assert/strict'
const box=mkdtempSync(resolve('target/consent-'))
let requests=0
const server=createServer((req,res)=>{requests++;req.resume();res.writeHead(200);res.end('{}')})
try{
 server.listen(17894,'127.0.0.1')
 await once(server,'listening')
 const image=resolve('target/ue/Saved/StagedBuilds/Windows/Probe/Binaries/Win64/Probe.exe')
 const game=spawn(image,['-NoAnalytics','-NoSound','-windowed','-ResX=480','-ResY=270','-d3d11','-NoSplash','-UserDir='+box,'-TestCrash'],{cwd:box,stdio:'ignore',windowsHide:true})
 const [exit]=await once(game,'exit')
 assert.notEqual(exit,0)
 console.log('Game exited. After closing the dialog press Enter.')
 await once(process.stdin,'data')
 await delay(3500)
 console.log('Reports received',requests)
 assert.equal(requests,0)
}finally{process.stdin.pause();server.close();rmSync(box,{recursive:true,maxRetries:5})}
