module.exports = {
  data: { header: Buffer.from("from the layout") },
  render(data) {
    return `${Buffer.isBuffer(data.header)} ${data.header}\n${data.content}\n${Buffer.isBuffer(data.footer)} ${data.footer}`;
  },
};
