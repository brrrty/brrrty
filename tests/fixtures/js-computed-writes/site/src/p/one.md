---
title: One
tags: post
date: 2020-01-02
linksTo: [/p/two/]
---
back: {{ backlinks | join: " " }}
mentions: {% for m in mentions %}{{ m.title }} {% endfor %}
out: {{ outbound | join: " " }}
