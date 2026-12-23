<script lang="ts">
 import {onMount} from 'svelte';
 import {Session,link,message,time} from './api';
 import Hardware from './Hardware.svelte';
 type Metrics={started:number;known:number;clean:number;crashed:number;unknown:number;pending:number;coverage:number|null;stability:number|null;recommendation:string};
 type Report={summary:Metrics;items:(Metrics & {build_id:string;release?:string})[];trend:{day:string;metrics:Metrics}[];truncated:boolean};
 type Alert={id:string;rule:string;status:string;at:string;attempts:number;error?:string};
 let {client,project,query}:{client:Session;project:string;query:URLSearchParams}=$props();
 let report=$state<Report>(), alerts=$state<Alert[]>([]), error=$state('');
 let comparison=$state<{new:string[];regressions:string[];shared:string[];before:Metrics;after:Metrics}>();
 const overview=$derived(query.get('view')==='overview');
 const pct=(n:number|null)=>n===null?'—':n.toFixed(2)+'%';
 function filters(){
   const params=new URLSearchParams(query);
   for(const k of ['project','view','base_build_id','build_id'])params.delete(k);
   if(!params.has('source'))params.set('source','trusted');
   return params
 }
 function apply(e:SubmitEvent){
   e.preventDefault();
   const params=new URLSearchParams({view:overview?'overview':'releases'});
   for(const [k,v] of new FormData(e.target as HTMLFormElement)){
     if(v)params.set(k,['from','to'].includes(k)?v+':00Z':String(v))
   }
   location.hash=link(project,params)
 }
 function events(id:string){const params=filters();params.set('build_id',id);return link(project,params)}
 onMount(async()=>{
   try{
    const args={...Object.fromEntries(filters()),project_id:project};
    const op=<T,>(name:string,v:object)=>client.request<T>('/operations/'+name,'POST',v);
    const build_id=query.get('build_id'),base_build_id=query.get('base_build_id');
    report=await op<Report>('get_crash_statistics',build_id?{...args,build_id}:args);
    alerts=(await op<{items:Alert[]}>('list_alerts',{project_id:project})).items;
    if(build_id&&base_build_id)comparison=await op('compare_builds',{...args,base_build_id,build_id});
   }catch(e){error=message(e)}
 });
</script>
<section class="headline"><div class="kicker">Release health · UTC</div><h1>{overview?'Overview':'Releases'}</h1></section>
<form class="health" onsubmit={apply}>
 <label>Source<select name="source"><option value="trusted">Trusted</option><option value="client" selected={query.get('source')==='client'}>Client</option></select></label>
 {#each [['environment','Environment'],['channel','Channel'],['base_build_id','Baseline'],['build_id','Build']] as [k,label]}
 <label>{label}<input name={k} value={query.get(k)??''} placeholder={k==='base_build_id'?'Optional':'All'} /></label>
 {/each}
 {#each ['from','to'] as k}<label>{k==='from'?'From UTC':'Until UTC'}<input type="datetime-local" name={k} value={query.get(k)?.slice(0,16)??''}/></label>{/each}
 <button class="primary">Apply</button>
</form>
{#if error}<p class="danger" role="alert">{error}</p>{/if}
{#if report}
 {@const m=report.summary}
 <div class="metrics">
   <div><small>Known stability</small><strong>{pct(m.stability)}</strong>{m.clean} clean / {m.known} known</div>
   <div><small>Coverage</small><strong>{pct(m.coverage)}</strong>{m.known} known / {m.started} starts</div>
   <div><small>Crashes</small><strong>{m.crashed}</strong>{m.pending} pending · {m.unknown} unknown</div>
   <div><small>QA recommendation</small><strong data-qa={m.recommendation}>{m.recommendation}</strong>No channel changes</div>
 </div>
 {#if !m.started}
  <section class="panel box" role="status"><h2>Not enough data · no launches</h2>
   <p>Registering a build or uploading a crash does not record a launch. Check session_start, the reporter queue, channel and UTC filters.</p>
   <p>{filters().get('source')==='trusted'?'Showing trusted launches only. Check Client for ordinary game installs.':'Client sessions are for diagnosis only. QA requires a trusted test host.'}</p>
  </section>
 {:else if m.recommendation==='unknown'}
  <p role="status">{filters().get('source')==='client'?'Client sessions are excluded from QA decisions.':'Not enough data for QA. Check known outcomes and coverage.'}</p>
 {/if}
 {#if overview && report.trend.length}
 <section class="panel box"><h2>Stability by launch date</h2>
 {#each report.trend as row}<div class="day"><time>{row.day}</time><meter min="0" max="100" value={row.metrics.stability??0}></meter><b>{pct(row.metrics.stability)}</b><small>{row.metrics.started} starts</small></div>{/each}
 </section>
 {/if}
 {#if comparison}
 <section class="panel box"><h2>Compared with {query.get('base_build_id')}</h2>
 <p>{pct(comparison.before.stability)} → {pct(comparison.after.stability)} known stability</p>
 {#each [['New',comparison.new],['Returned',comparison.regressions],['In both',comparison.shared]] as pair}
 <p>{pair[0]} · {pair[1].length}
 {#each pair[1] as id}<a href={link(project,filters(),id)}>{id.slice(0,10)}</a> {/each}</p>
 {/each}
 </section>
 {/if}
 <section class="panel box"><h2>Builds</h2>
 <div class="scroll"><table>
 <thead><tr>{#each ['Build / version','Starts','Known','Crashes','Stability','Coverage','QA'] as name}<th>{name}</th>{/each}</tr></thead>
 <tbody>{#each report.items as item}<tr data-build={item.build_id}>
 <td><a href={events(item.build_id)}>{item.build_id}</a> <small>{item.release??''}</small></td>
 <td>{item.started}</td><td>{item.known}</td><td>{item.crashed}</td><td>{pct(item.stability)}</td><td>{pct(item.coverage)}</td><td data-qa={item.recommendation}>{item.started?item.recommendation:'No launches'}</td>
 </tr>{/each}</tbody></table></div>
 {#if report.truncated}<small>Up to 50 builds and 31 days shown. Narrow the date range or select a build.</small>{/if}
 </section>
 {#if !overview}<Hardware {client} {project} {query} />{/if}
 <section class="panel box"><h2>Alerts</h2>
 {#each alerts as alert}<p>{time(alert.at)} UTC · {alert.rule} · {alert.status} · {alert.attempts} attempts {alert.error??''}</p>{:else}<p>No notifications yet.</p>{/each}
 </section>
{/if}
<style>
 .health,.metrics{display:flex;flex-wrap:wrap;gap:12px;margin:20px 0;align-items:end}
 label{flex:1;min-width:120px;color:var(--hint);font-size:13px}
 input,select{width:100%;margin-top:5px}
 .metrics div{background:var(--surface);border:1px solid var(--edge);border-radius:12px;flex:1;min-width:190px;padding:20px;color:var(--hint);font-size:14px}
 strong{display:block;color:var(--text);font-size:30px;font-weight:600;margin:6px 0}
 [data-qa=fail]{color:#ff948a} [data-qa=pass]{color:var(--accent)}
 .box{margin:18px 0}.scroll{overflow:auto}table{width:100%;text-align:left;border-collapse:collapse}
 th,td{padding:12px 8px;white-space:nowrap;border-bottom:1px solid var(--edge)}th{color:var(--hint);font-weight:500}
 .day{display:flex;align-items:center;gap:14px}meter{flex:1;min-width:24px;accent-color:var(--accent)}a{color:var(--accent)}
</style>
