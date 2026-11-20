<script lang="ts">
  let { path, onpick, disabled = false, placeholder = "Choose a folder…", action = "Change" }: {
    path: string | null; onpick: () => void; disabled?: boolean; placeholder?: string; action?: string;
  } = $props();
</script>
<button class="path" class:unset={!path} type="button" {disabled} title={path ?? ""} onclick={onpick}>
  <span class="p">{#if path}<bdi>{path}</bdi>{:else}{placeholder}{/if}</span><span class="c">{path ? action : action === "Change" ? "Change" : action}</span>
</button>
