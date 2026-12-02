---
title: File
date: 2025-12-30
tags: posts
layout: lay.njk
---
{% mjs %}export const a = 1;{% endmjs %}
<script type="module" src="{% getBundleFileUrl "mjs" %}"></script>

File above.
