<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="2.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
	<xsl:template match="/">
		<html>
			<head>
				<style type="text/css">body { color: red; } a &gt; b { content: "&amp;"; }</style>
				<style type="text/css"><![CDATA[p > a { color: blue; }]]> /* two */<!-- no --></style>
				<style>i { color: green; }</style>
			</head>
			<body/>
		</html>
	</xsl:template>
</xsl:stylesheet>
