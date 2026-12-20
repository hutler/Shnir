import {execFileSync} from 'node:child_process'
import {resolve,join} from 'node:path'
import {copyFileSync,mkdirSync,cpSync,writeFileSync,readFileSync} from 'node:fs'
const win=process.platform==='win32'
const rid=win?'win-x64':'linux-x64'
const mode=process.env.SHNIR_MODE||'debug'
const root=resolve('target',mode),lib=win?'shnir_sdk.dll':'libshnir_sdk.so'
const out=resolve('target','clients',rid)
const run=(exe,...args)=>execFileSync(exe,args,{stdio:'inherit',windowsHide:true})
const cmake=process.env.CMAKE||'cmake'
mkdirSync(out,{recursive:true})
run('cargo','build','--locked','--workspace',...(mode==='release'?['--release']:[]))
run('cargo','build','--locked','-p','shnir-sdk','--example','offline',...(mode==='release'?['--release']:[]))
run(cmake,'-S','sdk/cpp','-B','target/client-cpp','-DSHNIR_LIB='+root.replaceAll('\\','/'),...(win?['-A','x64']:[]))
run(cmake,'--build','target/client-cpp','--config','Release')
const flags=['-c','Release','--artifacts-path',resolve('target/dotnet'),'-p:ShnirNative='+join(root,lib),'-p:ShnirRid='+rid,'-p:NuGetAudit=false']
run('dotnet','build','sdk/dotnet/Example',...flags)
run('dotnet','pack','sdk/dotnet/Shnir',...flags,'-o',out)
for(const name of [lib,...win?['shnir_sdk.dll.lib']:[],'shnir-reporter'+(win?'.exe':'')])copyFileSync(join(root,name),join(out,name))
for(const name of ['shnir.h','shnir.hpp'])copyFileSync('sdk/cpp/'+name,join(out,name))
copyFileSync('LICENSE',join(out,'LICENSE'))
for(const folder of ['shnir-sdk','shnir-core'])cpSync('crates/'+folder,join(out,'rust/crates',folder),{recursive:true})
const manifest=readFileSync('Cargo.toml','utf8').split('\n').filter(line=>!line.includes('{path="crates/')||line.startsWith('shnir-core=')).join('\n')
writeFileSync(join(out,'rust/Cargo.toml'),manifest)
copyFileSync('Cargo.lock',join(out,'rust/Cargo.lock'))
run('cargo','check','--offline','--manifest-path',join(out,'rust/Cargo.toml'),'--target-dir',resolve('target'),'-p','shnir-sdk')
