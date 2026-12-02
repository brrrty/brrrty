---
title: Late
date: 2025-12-29
tags: posts
layout: lay.njk
---
{% js %}K1{% endjs %}
<script>{% getBundle "js" %}</script>
<script>{% getBundle "js", "c" %}</script>

Titles: {% for p in collections.posts %}{{ p.data.title }} {% endfor %}
