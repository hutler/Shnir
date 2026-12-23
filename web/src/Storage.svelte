<script lang="ts">
  import {onMount} from 'svelte';
  import {type Session, type Project, message, pathPart, time} from './api';
  let {client,project,reload}:{client:Session;project?:Project;reload:()=>Promise<void>}=$props();
  type Report = {at:string;server_version:string;disk:{db_bytes:number;wal_bytes:number;free_bytes:number|null;accepting:boolean};
    stats:Record<string,number>;counters:Record<string,number>;cleanup:{events:number;files:number;bytes:number}};
  let value=$state<Report>(),error=$state(''),pending=$state(false);
  const bytes=(n:number|null)=>n===null?'Unknown':(n/1048576).toLocaleString('en',{maximumFractionDigits:2})+' MiB';
  async function load() {
    pending=true;
    error='';
    try { value=await client.request<Report>('/storage'); }
    catch (e) { error=message(e); }
    finally {pending=false;}
  }
  async function toggle() {
    if(!project || !confirm((project.archived?'Restore ':'Stop new writes to ')+project.project_id+'?'))return;
    pending=true;
    try {
      await client.request('/projects/'+pathPart(project.project_id),'PATCH',{archived:!project.archived});
      await reload();
      await load();
    } catch (e) {error=message(e);}
    finally {pending=false;}
  }
  function download() {
    const url=URL.createObjectURL(new Blob([JSON.stringify(value,null,2)],{type:'application/json'}));
    const a=document.createElement('a');
    a.href=url;
    a.download='shnir-status.json';
    a.click();
    setTimeout(()=>URL.revokeObjectURL(url),2000);
  }
  onMount(()=>{void load();});
</script>

<section>
  <a href={project ? '#project='+pathPart(project.project_id) : '#view=issues'}>← Projects</a>
  <h1>Server status</h1>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if value}
    <p>All projects · Shnir {value.server_version} · {time(value.at)} UTC</p>
    <button disabled={pending} onclick={load}>Refresh</button>
    <button disabled={pending} onclick={download}>Download diagnostics</button>
    <div class="grid">
      <article class="panel">
        <h2>Storage</h2>
        <p>Free {bytes(value.disk.free_bytes)} · {value.disk.accepting?'Above reserve':'Check disk reserve'}</p>
        <p>Database {bytes(value.disk.db_bytes)} · WAL {bytes(value.disk.wal_bytes)}</p>
        <p>Attachments {bytes(value.stats.blob_bytes)} · Symbols {bytes(value.stats.symbol_bytes)}</p>
        <h3>Cleanup preview</h3>
        <p>{value.cleanup.events} events · {value.cleanup.files} files · {bytes(value.cleanup.bytes)} in files</p>
      </article>
      <article class="panel">
        <h2>Processing</h2>
        <p>Queued {value.stats.queued} · Retrying {value.stats.retrying} · Quarantined {value.stats.quarantine}</p>
        <p>Notifications · {value.stats.notifications_pending} pending · {value.stats.notifications_failed} failed</p>
        <h3>Delivery counters</h3>
        {#each Object.entries(value.counters) as [key,n]}<p>{key.replaceAll('_',' ')} · {n}</p>{:else}No events yet.{/each}
      </article>
    </div>
    {#if project}
      <article class="panel">
        <h2>{project.name}</h2>
        <p>{project.archived?'Archived · reads only':'Active · accepting writes'}</p>
        <button disabled={pending} onclick={toggle}>{project.archived?'Restore project':'Archive project'}</button>
        <p>Permanent deletion requires a stopped server and an approved local purge plan.</p>
      </article>
    {/if}
  {:else if pending}Loading…{/if}
</section>
<style>
  section {margin:24px auto;overflow-wrap:anywhere}
  .grid {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,320px),1fr));gap:16px;margin:18px 0}
  article {padding:18px}
  button {margin:4px 0}
</style>
