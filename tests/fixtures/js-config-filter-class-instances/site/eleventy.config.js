class Entry {
  constructor(id, name) {
    this.id = id;
    this.name = name;
    this.children = [];
  }
  add(child) {
    this.children.push(child);
  }
}

module.exports = (config) => {
  config.addFilter("outline", (text) => {
    const top = [];
    for (const word of text.split(" ")) {
      const nested = word.startsWith("-");
      const entry = new Entry(word.replace("-", ""), word.replace("-", "").toUpperCase());
      if (nested) top[top.length - 1].add(entry);
      else top.push(entry);
    }
    return top;
  });
  config.addFilter("first_two", (list) => list.slice(0, 2));
};
