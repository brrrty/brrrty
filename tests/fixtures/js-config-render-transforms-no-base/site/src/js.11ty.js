module.exports = class {
  data() {
    return { permalink: "/js.xml", eleventyExcludeFromCollections: true };
  }
  async render({ collections }) {
    const post = collections.post[0];
    return `page: ${await this.renderTransforms(post.content, post.data.page)}\nnone: ${await this.renderTransforms(post.content)}\n`;
  }
};
