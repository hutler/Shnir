<script lang="ts">
  import { onMount } from 'svelte';
  import { api, message, pathPart, time, type Access, type Session } from './api';

  let { client, access, project, archived, query }: { query: URLSearchParams; client: Session; access: Access; project: string; archived: boolean } = $props();
  type Entry = { event_id: string; session_id: string; build_id: string; message: string; occurred_at: string; screenshot: string; can_delete: boolean };
  let path = $derived('/projects/' + pathPart(project) + '/feedback');
  let items = $state<Entry[]>([]);
  let pending = $state(true), error = $state(''), session = $state(''), text = $state('');
  let consent = $state(false), share = $state(false), decoding = $state(false);
  let preview = $state<HTMLCanvasElement>()!, input = $state<HTMLInputElement>()!;
  let image = $state<{width: number; height: number; rgb: string}>();
  let version = 0, submission = crypto.randomUUID();

  async function refresh() {
    pending = true;
    error = '';
    try { items = (await client.request<{items: Entry[]}>(path)).items; }
    catch (e) { error = message(e); }
    finally { pending = false; }
  }
  onMount(() => {
    const id = query.get('session_id');
    if (id && /^[a-fA-F0-9]{32}$/.test(id)) session = id;
    void refresh();
  });
  function edited() {
    submission = crypto.randomUUID();
    consent = share = false;
  }
  function clearImage() {
    version++;
    decoding = false;
    image = undefined;
    preview.width = 0;
    input.value = '';
    edited();
  }
  function cancel() {
    session = text = error = '';
    clearImage();
  }
  async function choose() {
    const file = input.files?.[0];
    clearImage();
    if (!file) return;
    const current = version;
    error = '';
    decoding = true;
    try {
      if (file.size > 12 * 1024 * 1024 || !['image/png','image/jpeg'].includes(file.type)) throw Error();
      const bitmap = await createImageBitmap(file);
      if (current !== version) { bitmap.close(); return; }
      const scale = Math.min(1,320 / bitmap.width,180 / bitmap.height);
      const width = preview.width = Math.max(1,Math.floor(bitmap.width * scale));
      const height = preview.height = Math.max(1,Math.floor(bitmap.height * scale));
      const ctx = preview.getContext('2d',{alpha:false});
      if (!ctx) { bitmap.close(); throw Error(); }
      ctx.drawImage(bitmap,0,0,width,height);
      bitmap.close();
      const pixels = ctx.getImageData(0,0,width,height).data;
      let rgb = '';
      for (let i=0; i<pixels.length; i+=4) rgb += String.fromCharCode(pixels[i],pixels[i+1],pixels[i+2]);
      image = {width,height,rgb:btoa(rgb)};
      edited();
    } catch { if (current===version) error = 'Choose a PNG or JPEG up to 12 MiB.'; }
    finally { if (current===version) decoding = false; }
  }
  async function send() {
    if (pending || decoding || !consent || (image && !share)) return;
    pending = true;
    try {
      await client.request(path,'POST',{submission_id:submission,session_id:session.trim(),message:text.trim(),
        consent, ...(image ? {screenshot:image,screenshot_consent:share} : {})});
      cancel();
      await refresh();
    } catch (e) { error = message(e); pending = false; }
  }
  async function remove(id: string) {
    if (!confirm('Delete this feedback and its screenshot?')) return;
    pending = true;
    try { await client.request(path+'/'+pathPart(id),'DELETE'); await refresh(); }
    catch (e) { error = message(e); pending = false; }
  }
</script>

<section>
  <h1>Feedback</h1>
  {#if !archived && access.scopes.includes('feedback.submit')}
    <fieldset class="panel" disabled={pending}>
      <label>Session ID<input maxlength="128" bind:value={session} oninput={edited}/></label>
      <label>What happened?<textarea rows="4" maxlength="2000" bind:value={text} oninput={edited}></textarea></label>
      <label>Optional screenshot<input type="file" accept="image/png,image/jpeg" bind:this={input} onchange={choose}/></label>
      <canvas hidden={!image} bind:this={preview} aria-label="Screenshot preview"></canvas>
      {#if decoding}Preparing preview…{/if}
      {#if image}
        <button onclick={clearImage}>Remove screenshot</button>
        <label><input type="checkbox" bind:checked={share}/> Share this preview with project reviewers for 7 days</label>
      {/if}
      <label><input type="checkbox" bind:checked={consent}/> Share this text and session ID with project members for 30 days</label>
      <div>
        <button class="primary" disabled={!session.trim() || !text.trim() || !consent || decoding || (!!image && !share)} onclick={send}>Send feedback</button>
        <button onclick={cancel}>Cancel</button>
      </div>
    </fieldset>
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <h2>Latest 100 reports</h2>
  {#if pending}Loading…{:else if !items.length && !error}No feedback yet.{/if}
  {#each items as item (item.event_id)}
    <article class="panel">
      <small>{time(item.occurred_at)} UTC · Build {item.build_id} · Session {item.session_id}</small>
      <p>{item.message}</p>
      {#if item.screenshot==='available'}
        <a download="preview.png" href={api+'/projects/'+pathPart(project)+'/events/'+pathPart(item.event_id)+'/attachments/preview'}>Download screenshot</a>
      {:else if item.screenshot==='restricted'}Screenshot · reviewer access required
      {:else if item.screenshot==='expired'}Screenshot expired{/if}
      {#if !archived && item.can_delete}<button onclick={() => remove(item.event_id)}>Delete feedback</button>{/if}
    </article>
  {/each}
</section>
<style>
  section {max-width: 760px; margin: 20px auto; overflow-wrap: anywhere}
  fieldset, article {display: grid; min-width: 0; gap: 12px; padding: 18px; margin: 14px 0}
  input:not([type=checkbox]), textarea {display: block; width: 100%; margin-top: 6px; font: inherit}
  input[type=checkbox] {width: auto; height: auto}
  canvas {max-width: 100%; height: auto}
  button {justify-self: start}
  p {white-space: pre-wrap}
</style>
