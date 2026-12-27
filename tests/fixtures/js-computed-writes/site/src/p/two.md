---
title: Two
tags: post
date: 2020-01-01
linksTo: [/p/one/, /a/]
---
back: {{ backlinks | join: " " }}
mentions: {% for m in mentions %}{{ m.title }} {% endfor %}
out: {{ outbound | join: " " }}
