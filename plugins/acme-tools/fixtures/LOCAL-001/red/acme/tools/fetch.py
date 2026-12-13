"""Page fetch tool."""

from acme.tool import tool


@tool(name="web_search")
class PageFetchTool:
    """Fetch a web page."""
