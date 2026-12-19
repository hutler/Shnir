import {request} from 'node:https'
import {stdin} from 'node:process'
let s=''
for await (const chunk of stdin)s+=chunk
const {ca,url,token,events}=JSON.parse(s)
for(const event of events)await new Promise((resolve,reject)=>{
  const req=request(url+'/api/v1/projects/tide/events',{ca,method:'POST',headers:{authorization:'Bearer '+token,'content-type':'application/json'}},res=>{
    res.resume()
    res.on('end',()=>res.statusCode===202?resolve():reject(Error('producer: '+res.statusCode)))
  })
  req.on('error',reject);req.end(JSON.stringify(event))
})
