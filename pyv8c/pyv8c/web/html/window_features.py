"""The reflected ``windowFeatures`` member shared by hyperlink and form elements."""

from ...foundation.arguments import dom_string


class WindowFeaturesMixin:
    """``[Reflect] attribute DOMString windowFeatures`` on the HTML elements that carry it."""

    def get_windowFeatures(self):
        return str(self.attributes.get("windowfeatures", ""))

    def set_windowFeatures(self, value):
        self._set_attribute("windowfeatures", str(dom_string(value)))
