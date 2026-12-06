<!-- Lucian UX/UI Prompt #440 · MIT License (c) 2026 Seokwoooo · https://lucianlabs.dev/uxui-prompt/#440 -->
<script lang="ts">
  let { active }: { active: boolean } = $props();
</script>

<svg class="u440" class:active viewBox="0 0 160 120" aria-hidden="true" fill="none">
  <path class="folder-back" d="M28 34a8 8 0 0 1 8-8h22a6 6 0 0 1 4.6 2.2l4.6 5.8H124a8 8 0 0 1 8 8v58a8 8 0 0 1-8 8H36a8 8 0 0 1-8-8z" />
  <g class="document">
    <rect x="50" y="12" width="60" height="70" rx="2" />
    <path d="m69 30 11-6 11 6v12l-11 6-11-6zM69 30l11 6 11-6m-11 6v12" />
  </g>
  <path class="folder-front" d="M22 56a8 8 0 0 1 8-8h100a8 8 0 0 1 8 8.6l-4.4 44a8 8 0 0 1-8 7.4H34.4a8 8 0 0 1-8-7.4z" />
  <path class="folder-slot" d="M66 78h28" />
</svg>

<style>
  .u440 { display: block; width: 132px; stroke: var(--line-strong); stroke-width: 1.3; }
  .folder-back { fill: var(--surface-hover); }
  .document > rect { fill: var(--surface); }
  .document > path { stroke: var(--text); stroke-linejoin: round; }
  .folder-front { fill: var(--panel); }
  .folder-slot { stroke: var(--text-subtle); }
  @media (prefers-reduced-motion: no-preference) {
    .u440.active .document { animation: enter .38s cubic-bezier(.2, .7, .3, 1) both; }
  }
  @keyframes enter { from { transform: translateY(12px); } }
</style>
