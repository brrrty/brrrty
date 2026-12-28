---
title: Notes
layout: base.liquid
permalink: "/{% set_local s = title | slugify %}{{ s }}-{{ title | slugify }}/index.html"
---
# {{ title }}

{% set_local x = 4 | times: 2 %}
Eight is *{{ x }}*.
