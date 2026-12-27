import {request} from 'node:https'
import {readFileSync} from 'node:fs'
import {createInterface} from 'node:readline'
import {requireThat as need,release} from './profile.mjs'

export async function summary(p,c){
  const payload=readFileSync(c.proof_file)
  need(payload.length<=32768)
  const data=await new Promise((resolve,reject)=>{
    const req=request(p.web_origin+'/machine/summary',{ca:readFileSync(c.ca),method:'POST',
      headers:{'Content-Type':'application/json','Content-Length':payload.length}},res=>{
      const chunks=[]
      let size=0
      res.on('error',reject)
      res.on('data',chunk=>{
        size+=chunk.length
        if(size>4096)res.destroy(Error('oversize'))
        else chunks.push(chunk)
      })
      res.on('end',()=>res.statusCode===200?resolve(Buffer.concat(chunks)):reject(Error('denied')))
    })
    req.setTimeout(8000,()=>req.destroy(Error('timeout')))
    req.on('error',reject)
    req.end(payload)
  })
  const {items}=JSON.parse(data)
  need(Array.isArray(items)&&items.length<=4)
  return {items:items.map(({severity,count})=>{
    need(['error','warning','fatal','info'].includes(severity)&&Number.isSafeInteger(count)&&count>=0)
    return {severity,count}
  })}
}

// The caller can neither select a target nor supply credentials through MCP.
export async function mcp(p,c,stream=process.stdin,write=v=>console.log(JSON.stringify(v))){
  let phase=0
  for await(const line of createInterface({input:stream,crlfDelay:Infinity})){
    let id=null
    try{
      need(line.length<=16384)
      const r=JSON.parse(line)
      need(r.jsonrpc==='2.0')
      if(r.method==='notifications/initialized'&&phase===1&&r.id===undefined){phase=2;continue}
      need(Number.isSafeInteger(r.id)||typeof r.id==='string'&&r.id.length<=96)
      id=r.id
      const ok=result=>write({jsonrpc:'2.0',id,result})
      if(r.method==='initialize'&&!phase){
        phase=1
        ok({protocolVersion:'2025-06-18',capabilities:{tools:{}},serverInfo:{name:'shnir-psina',version:release}})
      }else if(r.method==='ping')ok({})
      else if(phase===2&&r.method==='tools/list'){
        ok({tools:[{name:'shnir_summary',description:'Read aggregate severity counts for the configured project',
          inputSchema:{type:'object',properties:{},additionalProperties:false}}]})
      }else{
        need(phase===2&&r.method==='tools/call'&&r.params.name==='shnir_summary'&&
          Object.keys(r.params).every(k=>k==='name'||k==='arguments')&&JSON.stringify(r.params.arguments??{})==='{}')
        ok({content:[{type:'text',text:JSON.stringify(await summary(p,c))}]})
      }
    }catch{write({jsonrpc:'2.0',id,error:{code:-32602,message:'denied'}})}
  }
}
