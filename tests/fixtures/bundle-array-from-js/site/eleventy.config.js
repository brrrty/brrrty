module.exports = function (eleventyConfig) {
	eleventyConfig.addBundle("css", { transforms: [function (content) { return `/* start */\n${content}\n/* end */`; }] });
	eleventyConfig.addTemplateFormats("box");
	eleventyConfig.addExtension("box", {
		outputFileExtension: "html",
		compile: async function (inputContent) {
			return async (data) => {
				const css = this.config.javascriptFunctions.css;
				css([".a{color:red}", "  .b{color:blue}\n", "", ".a{color:red}"], "default", data.page.url);
				css([], "empty", data.page.url);
				css([".c{color:green}", ".b{color:blue}"], "default", data.page.url);
				css(["   "], "blank", data.page.url);
				css([".d{color:teal}"], "later", data.page.url);
				return inputContent;
			};
		},
	});
};
