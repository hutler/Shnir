import {spawn} from 'node:child_process'
import {createInterface} from 'node:readline'
import {once} from 'node:events'

// Never forward arbitrary network requests into this privileged pipe.
export function supervise(binary,data,listen) {
  const child=spawn(binary,['--data-dir',data,'serve','--listen',listen,'--psina-stdio'],{
    stdio:['pipe','pipe','inherit'],windowsHide:true
  })
  const stopped=once(child,'close').catch(()=>[-1])
  const lines=createInterface({input:child.stdout,crlfDelay:Infinity})[Symbol.asyncIterator]()
  child.stdin.on('error',()=>{})
  let chain=Promise.resolve(),closed=false
  function call(op,input) {
    const job=chain.then(async()=>{
      if(closed||child.exitCode!==null)throw Error('offline')
      const timer=setTimeout(()=>child.kill(),15000)
      try {
        child.stdin.write(JSON.stringify({op,input})+'\n')
        const line=await lines.next()
        if(line.done)throw Error('offline')
        const response=JSON.parse(line.value)
        if(response.ok!==true)throw Error('denied')
        return response.data
      } finally {clearTimeout(timer)}
    })
    chain=job.catch(()=>{})
    return job
  }
  async function close(){
    closed=true
    child.stdin.end()
    const timer=setTimeout(()=>child.kill(),6000)
    try {return (await stopped)[0]} finally {clearTimeout(timer)}
  }
  return {call,close,stopped}
}
