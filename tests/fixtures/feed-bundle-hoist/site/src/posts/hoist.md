---
title: Hoist
date: 2025-12-30
tags: posts
layout: hoist.njk
---
{% js "b" %}B1{% endjs %}
<script>{% getBundle "js", "b" %}</script>
<script>{% getBundle "js", "b" %}</script>

Hoisted above.
