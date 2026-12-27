// Build-side tool only. The extracted package and installer have no JS runtime dependency.
import {createHash,generateKeyPairSync,sign,createPrivateKey,createPublicKey} from 'node:crypto'
import {mkdirSync,writeFileSync,readFileSync,copyFileSync,readdirSync,statSync,existsSync} from 'node:fs'
import {execFileSync} from 'node:child_process'
import {basename,dirname,join,resolve} from 'node:path'
import {gzipSync} from 'node:zlib'
import {pathToFileURL} from 'node:url'
export const ext=process.platform==='win32'?'.exe':''
export const sha=b=>createHash('sha256').update(b).digest('hex')
export function trust(path,key){
  const pub=createPublicKey(key).export({format:'jwk'})
  if(pub.crv!=='Ed25519')throw Error('Use an Ed25519 signing key')
  writeFileSync(path,Buffer.from(pub.x,'base64url'),{flag:'wx'})
}
function inventory(payload){
  const output=execFileSync('cargo',['metadata','--locked','--offline','--format-version','1','--filter-platform',
    process.platform==='win32'?'x86_64-pc-windows-msvc':'x86_64-unknown-linux-gnu'],{maxBuffer:64*1024*1024})
  const meta=JSON.parse(output)
  const list=[]
  for(const p of meta.packages.filter(p=>p.source)){
    list.push({name:p.name,version:p.version,license:p.license,source:p.repository})
    const dir=dirname(p.manifest_path)
    for(const f of readdirSync(dir).filter(n=>/^(license|licence|notice|copyright)([-.].*)?$/i.test(n))){
      if(!statSync(join(dir,f)).isFile())continue
      const dest=join(payload,'notices',p.name+'-'+p.version)
      mkdirSync(dest,{recursive:true})
      copyFileSync(join(dir,f),join(dest,f))
    }
  }
  for(const [path,p] of Object.entries(JSON.parse(readFileSync('web/package-lock.json')).packages)){
    if(!path)continue
    list.push({name:path.slice(13),version:p.version,license:p.license,source:p.resolved})
    const dir=join('web',path)
    if(!existsSync(dir))continue
    for(const f of readdirSync(dir).filter(n=>/^(license|licence|notice|copyright)([-.].*)?$/i.test(n))){
      if(!statSync(join(dir,f)).isFile())continue
      const dest=join(payload,'notices',path.slice(13).replaceAll('@','').replaceAll('/','-')+'-'+p.version)
      mkdirSync(dest,{recursive:true});copyFileSync(join(dir,f),join(dest,f))
    }
  }
  writeFileSync(join(payload,'components.json'),JSON.stringify(list,null,2))
}
export function pack(dir,bin,key,{full=false,schema=5,testOnly=true}={}){
  const payload=join(dir,'payload'),name='shnir'+ext
  mkdirSync(dir);mkdirSync(payload)
  const version=execFileSync(bin,['--version'],{windowsHide:true,encoding:'utf8'}).trim().split(' ')[1]
  copyFileSync(bin,join(payload,name))
  copyFileSync('LICENSE',join(payload,'LICENSE'))
  if(full){
    for(const folder of ['examples','docs','schemas','suite']){
      for(const path of readdirSync(folder,{recursive:true})){
        if(!/\.(md|json|toml|mjs)$/.test(path))continue
        const dest=join(payload,folder,path)
        mkdirSync(dirname(dest),{recursive:true})
        copyFileSync(join(folder,path),dest)
      }
    }
    const reporter='shnir-reporter'+ext
    copyFileSync(join(dirname(bin),reporter),join(payload,reporter))
    if(testOnly){
      mkdirSync(join(payload,'qa'))
      for(const test of ['live','ax','agent-ops','a10','backup','codex','failures','maintenance','setup','restore-scale','offline']){
        copyFileSync('tests/'+test+'.mjs',join(payload,'qa',test+'.mjs'))
      }
      mkdirSync(join(payload,'tools'))
      copyFileSync('tools/package.mjs',join(payload,'tools','package.mjs'))
    }
    inventory(payload)
  }
  const files={}
  for(const n of readdirSync(payload,{recursive:true}).sort()){
    if(statSync(join(payload,n)).isFile())files[n.replaceAll('\\','/')]=sha(readFileSync(join(payload,n)))
  }
  const platform=process.platform==='win32'?'windows-x86_64':'linux-x86_64'
  const manifest=Buffer.from(JSON.stringify({product:'shnir',format:1,version,platform,schema,testOnly,files},null,2))
  writeFileSync(join(dir,'manifest.json'),manifest)
  writeFileSync(join(dir,'manifest.sig'),sign(null,manifest,key))
  return sha(manifest)
}
// Fixed-order USTAR with no timestamps, owner names or machine-specific file modes.
export function archiveBytes(dir){
  const blocks=[]
  const octal=(n,len)=>n.toString(8).padStart(len-1,'0')+'\0'
  for(const name of readdirSync(dir,{recursive:true}).map(s=>s.replaceAll('\\','/')).sort()){
    const source=join(dir,name)
    if(!statSync(source).isFile())continue
    const path='package/'+name
    if(Buffer.byteLength(path)>100||!/^[a-zA-Z0-9._/-]+$/.test(path))throw Error('Unsupported archive path '+path)
    const b=readFileSync(source),h=Buffer.alloc(512)
    h.write(path)
    h.write(octal(['payload/shnir','payload/shnir-reporter'].includes(name)?0o755:0o644,8),100)
    for(const offset of [108,116])h.write(octal(0,8),offset)
    h.write(octal(b.length,12),124);h.write(octal(0,12),136)
    h.fill(32,148,156);h.write('0',156);h.write('ustar\0'+'00',257)
    h.write(octal(h.reduce((a,b)=>a+b,0),7)+' ',148)
    blocks.push(h,b,Buffer.alloc((512-b.length%512)%512))
  }
  blocks.push(Buffer.alloc(1024))
  return gzipSync(Buffer.concat(blocks),{level:6})
}
if(import.meta.url===pathToFileURL(process.argv[1]).href){
  const [output,bin,keyFile]=process.argv.slice(2)
  if(!output||!bin||!keyFile||process.arch!=='x64'||!['linux','win32'].includes(process.platform))
    throw Error('usage: node tools/package.mjs <new directory> <shnir binary> <private PEM path or --test-key>')
  const root=resolve(output),testOnly=keyFile==='--test-key'
  const key=testOnly?generateKeyPairSync('ed25519').privateKey:createPrivateKey(readFileSync(keyFile))
  mkdirSync(root)
  trust(join(root,'trust.pub'),key)
  const manifest=pack(join(root,'package'),resolve(bin),key,{full:true,testOnly})
  const archive=join(root,'shnir-'+process.platform+'-x64.tar.gz')
  const tarball=archiveBytes(join(root,'package'))
  if(!tarball.equals(archiveBytes(join(root,'package'))))throw Error('Inconsistent package')
  writeFileSync(archive,tarball,{flag:'wx'})
  const checksum=sha(readFileSync(archive))
  writeFileSync(archive+'.sha256',checksum+'  '+basename(archive)+'\n')
  console.log(JSON.stringify({testOnly,manifest,checksum,bootstrap:sha(readFileSync(bin)),publicKey:sha(readFileSync(join(root,'trust.pub')))}))
}
